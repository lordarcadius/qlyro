//! Times saving and searching in a history of 100,000 items, or of the number given after `--`.
//! With the full path of a `.db` file after `--`, it also leaves a copy of the filled history there.

use std::time::{Duration, Instant};

use qlyro_core::{Clip, Export, Format, Scope, Search, SearchOptions, Store, TEXT};

const ROUNDS: usize = 15;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }

    fn word(&mut self) -> String {
        const PARTS: [&str; 24] = [
            "ta", "re", "lo", "mi", "con", "ver", "ing", "pro", "st", "ex", "da", "ble", "un",
            "ser", "ka", "ment", "or", "pa", "ti", "gu", "ne", "ch", "al", "so",
        ];
        let rank = self.below(60_000) * self.below(60_000) / 60_000;
        let mut seed = Random(rank * 7919 + 1);
        (0..2 + rank % 3)
            .map(|_| PARTS[seed.below(24) as usize])
            .collect()
    }

    fn text(&mut self, i: u64) -> String {
        match self.below(10) {
            0..=2 => format!(
                "https://{}.example.com/{}/{i}?q={}",
                self.word(),
                self.word(),
                self.word()
            ),
            3 => format!("{:016x}{:016x}", self.below(u64::MAX), self.below(u64::MAX)),
            _ => {
                let count = if self.below(20) == 0 {
                    400
                } else {
                    3 + self.below(30)
                };
                let words: Vec<_> = (0..count).map(|_| self.word()).collect();
                format!("{} {i}", words.join(" "))
            }
        }
    }
}

fn clip(text: String) -> Clip {
    let data = text.into_bytes();
    Clip::new(vec![Format {
        name: TEXT.into(),
        data,
    }])
    .unwrap()
}

fn main() {
    let items: u64 = std::env::args()
        .find_map(|a| a.parse().ok())
        .unwrap_or(100_000);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let mut store = Store::open(&path).unwrap();
    let mut settings = store.settings().unwrap();
    settings.max_items = items as u32;
    store.save_settings(&settings).unwrap();

    let mut random = Random(42);
    let mut slowest = Duration::ZERO;
    let start = Instant::now();
    for i in 1..=items {
        let text = match i {
            500 => "remember the clipboard manager".to_string(),
            501 => "quarterly invoice for Bengaluru".to_string(),
            _ => random.text(i),
        };
        let begin = Instant::now();
        store.save(clip(text), i as i64).unwrap();
        slowest = slowest.max(begin.elapsed());
    }
    println!(
        "fill: {:.1} s, slowest save {slowest:.1?}",
        start.elapsed().as_secs_f32()
    );
    println!(
        "file: {} MB",
        std::fs::metadata(&path).unwrap().len() / 1_000_000
    );
    let begin = Instant::now();
    for i in 1..=200 {
        store
            .save(clip(random.text(items + i)), (items + i) as i64)
            .unwrap();
    }
    println!("save when full: {:.2?} each", begin.elapsed() / 200);
    if let Some(copy) = std::env::args().find(|a| a.starts_with('/') && a.ends_with(".db")) {
        store.save_copy(copy.as_ref()).unwrap();
    }

    // A small tag on items without the common "ing", and a large one.
    let small = store.add_tag("Small").unwrap();
    let large = store.add_tag("Large").unwrap();
    let page = store.recent(400).unwrap();
    for item in page
        .iter()
        .filter(|item| !item.text.contains("ing"))
        .take(50)
    {
        store.set_tag(item.id, small, true).unwrap();
    }
    let half = store.recent(items as usize / 2).unwrap();
    for item in half {
        store.set_tag(item.id, large, true).unwrap();
    }

    let begin = Instant::now();
    let mut search = Search::open(&path).unwrap();
    println!("open search: {:.1?}", begin.elapsed());
    let plain = SearchOptions::default();
    let case = SearchOptions {
        case_sensitive: true,
        ..plain
    };
    let regex = SearchOptions {
        regex: true,
        ..plain
    };
    let inside = |tag| SearchOptions {
        scope: Scope::Tag(tag),
        ..plain
    };
    for (label, query, options) in [
        ("exact, rare", "clipboard manager", plain),
        ("exact, common", "ing", plain),
        ("exact, middle of a word", "lipboar", plain),
        ("exact, none", "zzqqxx", plain),
        ("two letters, none", "zq", plain),
        ("all words", "manager remember", plain),
        ("common and short, none", "ing zq", plain),
        ("near, one word", "clipbaord", plain),
        ("near, two words", "invioce bengalru", plain),
        ("near, common", "exampel", plain),
        ("near, unfinished", "clibpo", plain),
        ("case-sensitive", "Bengaluru", case),
        ("case-sensitive, none", "ING", case),
        ("regex, rare", r"invoice for \w+$", regex),
        ("small tag, common, none", "ing", inside(small)),
        ("small tag, two letters", "zq", inside(small)),
        ("large tag, common", "ing", inside(large)),
        ("large tag, none", "zzqqxx", inside(large)),
        ("large tag, two letters", "zq", inside(large)),
    ] {
        let mut times: Vec<Duration> = (0..ROUNDS)
            .map(|_| {
                let begin = Instant::now();
                search.find(query, options, 50).unwrap();
                begin.elapsed()
            })
            .collect();
        times.sort();
        let hits = search.find(query, options, 50).unwrap().len();
        println!(
            "{label:<26} {hits:>3} hits  median {:>8.2?}  slowest {:>8.2?}",
            times[ROUNDS / 2],
            times[ROUNDS - 1]
        );
    }

    store.set_pinned(500, true).unwrap();
    let mut time = |label: &str, step: &mut dyn FnMut(&mut Store)| {
        let begin = Instant::now();
        step(&mut store);
        println!("{label:<26} {:>8.2?}", begin.elapsed());
    };
    time("small tag, first page", &mut |s| {
        drop(s.list(Scope::Tag(small), i64::MAX, 50))
    });
    time("large tag, first page", &mut |s| {
        drop(s.list(Scope::Tag(large), i64::MAX, 50))
    });
    time("tags and their counts", &mut |s| drop(s.tags()));
    let export = dir.path().join("export.qlyro");
    time("export", &mut |s| s.export(&export).unwrap());
    let mut empty = Store::open(&dir.path().join("empty.db")).unwrap();
    time("check the export", &mut |_| {
        drop(Export::open(&export).unwrap())
    });
    time("import", &mut |_| {
        Export::open(&export)
            .unwrap()
            .import(&mut empty, |_| ())
            .unwrap();
    });
    time("delete a large tag", &mut |s| s.delete_tag(large).unwrap());
    time("first page", &mut |s| drop(s.unpinned(i64::MAX, 50)));
    time("position of the oldest", &mut |s| drop(s.position(0)));
    time("clear all", &mut |s| s.remove_unkept().unwrap());
    time("first page after a clear", &mut |s| {
        drop(s.unpinned(i64::MAX, 50))
    });
    time("undo the clear", &mut |s| s.undo_remove().unwrap());
    time("clear all again", &mut |s| s.remove_unkept().unwrap());
    time("delete for good", &mut |s| s.purge_removed().unwrap());
}
