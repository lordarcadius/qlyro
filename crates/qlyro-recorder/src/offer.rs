use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::Result;
use qlyro_core::{Format, TEXT};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, PropMode,
    SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, Window,
};
use x11rb::wrapper::ConnectionExt as _;

use crate::x::X;

const PART_BYTES: usize = 256 * 1024;
const PATIENCE: Duration = Duration::from_secs(30);

/// A saved copy that the recorder offers to other apps.
pub struct Offer {
    entries: Vec<(Atom, Rc<Vec<u8>>)>,
}

/// A large format on its way to another app, sent in parts.
struct Transfer {
    requestor: Window,
    property: Atom,
    target: Atom,
    data: Rc<Vec<u8>>,
    sent: usize,
    deadline: Instant,
}

/// Transfers that continue even after another app takes the clipboard.
#[derive(Default)]
pub struct Transfers(Vec<Transfer>);

impl Offer {
    pub fn new(x: &X, formats: Vec<Format>) -> Result<Self> {
        let mut entries = Vec::new();
        for format in formats {
            let data = Rc::new(format.data);
            entries.push((x.atom(&format.name)?, data.clone()));
            if format.name == TEXT {
                for name in ["UTF8_STRING", "text/plain"] {
                    entries.push((x.atom(name)?, data.clone()));
                }
                if data.is_ascii() {
                    entries.push((AtomEnum::STRING.into(), data));
                }
            }
        }
        Ok(Self { entries })
    }
}

impl Transfers {
    pub fn answer(
        &mut self,
        x: &X,
        offer: Option<&Offer>,
        request: SelectionRequestEvent,
    ) -> Result<()> {
        let property = match request.property {
            0 => request.target,
            property => property,
        };
        // The app gave up on an earlier transfer to this place, whose parts would mix into this one.
        self.0
            .retain(|t| t.requestor != request.requestor || t.property != property);
        let accepted = offer.is_some_and(|offer| self.send(x, offer, &request, property).is_ok());
        let reply = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if accepted { property } else { 0 },
        };
        x.conn
            .send_event(false, request.requestor, EventMask::NO_EVENT, reply)?;
        Ok(())
    }

    fn send(
        &mut self,
        x: &X,
        offer: &Offer,
        request: &SelectionRequestEvent,
        property: Atom,
    ) -> Result<()> {
        let (requestor, target) = (request.requestor, request.target);
        if target == x.targets {
            let mut atoms: Vec<Atom> = offer.entries.iter().map(|(atom, _)| *atom).collect();
            atoms.push(x.targets);
            let kind = AtomEnum::ATOM;
            x.conn
                .change_property32(PropMode::REPLACE, requestor, property, kind, &atoms)?;
            return Ok(());
        }
        let entry = offer.entries.iter().find(|(atom, _)| *atom == target);
        let (_, data) = entry.ok_or_else(|| anyhow::anyhow!("format not offered"))?;
        if data.len() <= PART_BYTES {
            x.conn
                .change_property8(PropMode::REPLACE, requestor, property, target, data)?;
            return Ok(());
        }
        let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        x.conn.change_window_attributes(requestor, &watch)?;
        let size = [data.len() as u32];
        x.conn
            .change_property32(PropMode::REPLACE, requestor, property, x.incr, &size)?;
        self.0.push(Transfer {
            requestor,
            property,
            target,
            data: data.clone(),
            sent: 0,
            deadline: Instant::now() + PATIENCE,
        });
        Ok(())
    }

    /// The receiving app took a part, so it is ready for the next one. An empty part ends it.
    pub fn part_taken(&mut self, x: &X, window: Window, property: Atom) -> Result<()> {
        let matches = |t: &Transfer| t.requestor == window && t.property == property;
        let Some(index) = self.0.iter().position(matches) else {
            return Ok(());
        };
        let transfer = &mut self.0[index];
        let end = (transfer.sent + PART_BYTES).min(transfer.data.len());
        let part = &transfer.data[transfer.sent..end];
        x.conn
            .change_property8(PropMode::REPLACE, window, property, transfer.target, part)?;
        let finished = part.is_empty();
        transfer.sent = end;
        transfer.deadline = Instant::now() + PATIENCE;
        if finished {
            self.0.remove(index);
        }
        Ok(())
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.0.iter().map(|t| t.deadline).min()
    }

    pub fn drop_stuck(&mut self, now: Instant) {
        self.0.retain(|t| t.deadline > now);
    }
}
