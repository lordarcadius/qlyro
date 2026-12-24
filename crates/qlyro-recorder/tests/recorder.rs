mod support;

use std::time::{Duration, Instant};

use qlyro_core::{Format, Kind, TEXT, URI_LIST};
use support::{Copy, Session, paste, paste_after_a_stall, settle, wait_until};

const PASSWORD_MARK: &str = "x-kde-passwordManagerHint";

fn format(name: &str, data: &[u8]) -> Format {
    Format {
        name: name.into(),
        data: data.to_vec(),
    }
}

/// What GNOME offers after the source app closes: the plain text and nothing else.
fn leftover(text: &str) -> Copy {
    Copy::of(&[(TEXT, text.as_bytes()), ("UTF8_STRING", text.as_bytes())])
}

#[test]
fn saves_every_format_unchanged() {
    let session = Session::recording();
    let app = session.app();
    let picture: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();

    app.copy(Copy::of(&[
        ("STRING", b"bold"),
        ("text/html", b"<b>bold</b>"),
        (TEXT, "bold\r\nनमस्ते".as_bytes()),
        ("UTF8_STRING", "bold\nनमस्ते".as_bytes()),
        ("application/x-app", &[0, 255, 7]),
        ("TEXT", b"bold"),
    ]));
    let items = session.wait_for_items(1);
    assert_eq!(items[0].kind, Kind::Text);
    assert_eq!(
        session.formats(&items[0]),
        [
            format(TEXT, "bold\nनमस्ते".as_bytes()),
            format("text/html", b"<b>bold</b>"),
            format("application/x-app", &[0, 255, 7]),
        ]
    );

    app.copy(Copy::of(&[("image/bmp", b"BM"), ("image/png", &picture)]));
    let items = session.wait_for_items(2);
    assert_eq!(items[0].kind, Kind::Image);
    assert_eq!(session.formats(&items[0]), [format("image/png", &picture)]);

    let files: [(&str, &[u8]); 3] = [
        ("x-special/gnome-copied-files", b"copy\nfile:///a%20b"),
        (TEXT, b"/a b"),
        (URI_LIST, b"file:///a%20b\r\n"),
    ];
    app.copy(Copy::of(&files));
    let items = session.wait_for_items(3);
    assert_eq!((items[0].kind, &*items[0].text), (Kind::Files, "/a b"));
    let [special, text, list] = files.map(|(name, data)| format(name, data));
    assert_eq!(session.formats(&items[0]), [list, text, special]);
}

#[test]
fn saves_50_copies_made_20_ms_apart() {
    let session = Session::recording();
    let app = session.app();
    for i in 0..50 {
        app.copy_text(&format!("copy {i}"));
        std::thread::sleep(Duration::from_millis(20));
    }
    session.wait_for_items(50);
    let expected: Vec<_> = (0..50).rev().map(|i| format!("copy {i}")).collect();
    assert_eq!(session.texts(), expected);
}

#[test]
fn saves_a_small_copy_made_during_a_100_mb_copy() {
    let session = Session::recording();
    let (slow, quick) = (session.app(), session.app());
    let big = "0123456789abcde\n".repeat(100 * 65_536);
    let copy = Copy::of(&[("UTF8_STRING", big.as_bytes()), ("text/html", b"<p>")]);
    slow.copy(copy.slowly(Duration::from_millis(2)));
    std::thread::sleep(Duration::from_millis(200));
    quick.copy_text("small");
    assert_eq!(session.wait_for_items(1)[0].text, "small");
    let items = session.wait_for_items(2);
    assert_eq!(items[0].text, "small");
    assert!(session.formats(&items[1]) == [format(TEXT, big.as_bytes())]);
}

#[test]
fn a_stuck_app_does_not_hold_up_other_copies() {
    let session = Session::recording();
    let (stuck, other) = (session.app(), session.app());
    stuck.copy(Copy::of(&[("UTF8_STRING", b"lost")]).stuck_on("UTF8_STRING"));
    settle();
    other.copy_text("one");
    session.wait_for_items(1);
    let half = [("UTF8_STRING", &b"half"[..]), ("text/html", b"<p>")];
    stuck.copy(Copy::of(&half).stuck_on("text/html"));
    settle();
    other.copy_text("two");
    session.wait_for_items(3);
    assert_eq!(session.texts(), ["two", "half", "one"]);
}

#[test]
fn a_broken_list_of_formats_does_not_stop_the_recorder() {
    let session = Session::recording();
    let app = session.app();
    app.copy(Copy::of(&[("UTF8_STRING", b"one")]).with_broken_list());
    session.wait_for_items(1);
    app.copy_text("two");
    session.wait_for_items(2);
}

#[test]
fn a_cut_short_copy_keeps_the_formats_saved_before() {
    let session = Session::recording();
    let app = session.app();
    let rich = || Copy::of(&[("UTF8_STRING", b"rich"), ("text/html", b"<b>rich</b>")]);
    app.copy(rich());
    let full = session.formats(&session.wait_for_items(1)[0]);
    app.copy_text("between");
    session.wait_for_items(2);
    app.copy(rich().stuck_on("text/html"));
    settle();
    app.copy_text("next");
    let items = session.wait_for_items(3);
    assert_eq!(session.texts(), ["next", "rich", "between"]);
    assert_eq!(session.formats(&items[1]), full);
}

#[test]
fn skips_a_copy_over_the_size_limit() {
    let session = Session::recording();
    session.change_settings(|s| s.max_copy_mb = 5);
    let (app, gnome) = (session.app(), session.app());
    // The recorder reads settings after each copy, so only the second one is stopped halfway.
    for _ in 0..2 {
        let large_app = session.app();
        large_app.copy_text(&"x".repeat(6_000_000));
        settle();
        large_app.close();
        gnome.copy(leftover(&"x".repeat(4 * 1024 * 1024)));
        settle();
        assert!(session.items().is_empty());
    }
    let extra = vec![b'x'; 6_000_000];
    app.copy(Copy::of(&[
        ("UTF8_STRING", b"small"),
        ("text/html", &extra),
    ]));
    let items = session.wait_for_items(1);
    assert_eq!(session.formats(&items[0]), [format(TEXT, b"small")]);
}

#[test]
fn a_format_over_the_size_limit_does_not_cost_the_item_its_saved_one() {
    let session = Session::recording();
    session.change_settings(|settings| settings.max_copy_mb = 1);
    let app = session.app();
    app.copy(Copy::of(&[
        ("UTF8_STRING", b"cell"),
        ("text/html", b"<b>cell</b>"),
    ]));
    let before = session.wait_for_items(1);
    let huge = vec![b'x'; 1_500_000];
    app.copy(Copy::of(&[("UTF8_STRING", b"cell"), ("text/html", &huge)]));
    wait_until("the second copy", || {
        session.items()[0].copied > before[0].copied
    });
    let formats = session.formats(&session.items()[0]);
    assert_eq!(
        formats,
        [format(TEXT, b"cell"), format("text/html", b"<b>cell</b>")]
    );
}

#[test]
fn saves_the_next_copy_after_one_over_the_size_limit() {
    let session = Session::recording();
    session.change_settings(|s| s.max_copy_mb = 1);
    let app = session.app();
    let screenshot = Copy::of(&[("image/png", b"\x89PNG screenshot")]);
    for (count, next) in [
        (1, leftover("first")),
        (2, screenshot),
        (3, leftover("last")),
    ] {
        app.copy_text(&"x".repeat(2_000_000));
        settle();
        app.copy(next);
        session.wait_for_items(count);
        settle();
        assert_eq!(session.items().len(), count);
    }
}

#[test]
fn leaves_plain_text_from_an_app_on_the_clipboard() {
    let session = Session::recording();
    let (app, plain_app) = (session.app(), session.app());
    app.copy(Copy::of(&[
        ("UTF8_STRING", b"cell"),
        ("text/html", b"<b>cell</b>"),
    ]));
    session.wait_for_items(1);
    plain_app.copy(leftover("cell"));
    settle();
    assert_eq!(paste(&session.display, "text/html"), None);
    let items = session.items();
    assert_eq!(session.formats(&items[0]), [format(TEXT, b"cell")]);
}

#[test]
fn keeps_all_formats_when_gnome_offers_its_copy_late() {
    let session = Session::recording();
    let (app, gnome) = (session.app(), session.app());
    app.copy(Copy::of(&[
        ("UTF8_STRING", b"cell"),
        ("text/html", b"<b>cell</b>"),
    ]));
    let items = session.wait_for_items(1);
    app.close();
    let html = || paste(&session.display, "text/html").is_some();
    wait_until("the full copy", html);
    gnome.copy(leftover("cell"));
    wait_until("the full copy again", html);
    assert_eq!(session.formats(&items[0]).len(), 2);
}

#[test]
fn never_saves_a_password() {
    let mut session = Session::recording();
    let (manager, gnome) = (session.app(), session.app());
    manager.copy(Copy::of(&[
        ("UTF8_STRING", b"hunter2"),
        (PASSWORD_MARK, b"secret"),
    ]));
    settle();
    manager.close();
    gnome.copy(leftover("hunter2"));
    settle();
    assert!(session.items().is_empty());

    session.kill_recorder();
    session.start_recorder();
    settle();
    assert!(session.items().is_empty());

    gnome.copy(leftover("not a password"));
    session.wait_for_items(1);
    for file in ["history.db", "history.db-wal"] {
        let content = std::fs::read(session.database().with_file_name(file)).unwrap();
        assert!(!content.windows(7).any(|w| w == b"hunter2"), "{file}");
    }
}

#[test]
fn never_saves_a_password_sent_as_an_earlier_copy() {
    let session = Session::recording();
    let manager = session.app();
    let password = [
        ("UTF8_STRING", &b"hunter2"[..]),
        (PASSWORD_MARK, &b"secret"[..]),
    ];
    let user_name = || Copy::of(&[("UTF8_STRING", b"user name")]).late_on("UTF8_STRING");
    manager.copy(user_name());
    settle();
    manager.copy(Copy::of(&password));
    settle();
    assert!(session.items().is_empty());

    manager.copy(user_name());
    settle();
    manager.copy_text("not a password");
    session.wait_for_items(1);
}

#[test]
fn never_saves_a_password_without_a_modern_text_format() {
    let session = Session::recording();
    let (manager, gnome) = (session.app(), session.app());
    manager.copy(Copy::of(&[
        ("text/plain", b"hunter2"),
        (PASSWORD_MARK, b"secret"),
    ]));
    settle();
    manager.close();
    gnome.copy(Copy::of(&[
        ("text/plain", b"hunter2"),
        ("STRING", b"hunter2"),
    ]));
    settle();
    assert!(session.items().is_empty());
}

#[test]
fn saves_nothing_in_private_mode() {
    let session = Session::recording();
    let (app, gnome) = (session.app(), session.app());
    session.change_settings(|s| s.private = true);
    app.copy(Copy::of(&[
        ("UTF8_STRING", b"private\ntext"),
        ("text/html", b"<p>private text"),
    ]));
    settle();
    session.change_settings(|s| s.private = false);
    app.close();
    gnome.copy(leftover("private\r\ntext"));
    settle();
    assert!(session.items().is_empty());
    gnome.copy(leftover("public text"));
    session.wait_for_items(1);
}

#[test]
fn a_copy_started_in_private_mode_stays_private() {
    let session = Session::recording();
    let app = session.app();
    session.change_settings(|s| s.private = true);
    let large = vec![b'x'; 2_000_000];
    app.copy(Copy::of(&[("UTF8_STRING", &large)]).slowly(Duration::from_millis(100)));
    std::thread::sleep(Duration::from_millis(200));
    session.change_settings(|s| s.private = false);
    std::thread::sleep(Duration::from_secs(2));
    assert!(session.items().is_empty());
}

#[test]
fn puts_the_full_copy_back_after_its_app_closes() {
    let session = Session::recording();
    let (app, gnome) = (session.app(), session.app());
    let html = "<i>cell</i>".repeat(100_000);
    app.copy(Copy::of(&[
        ("UTF8_STRING", b"two\ncells"),
        ("text/html", html.as_bytes()),
    ]));
    session.wait_for_items(1);
    app.close();
    gnome.copy(leftover("two\r\ncells"));
    let pasted = |target: &str| paste(&session.display, target);
    wait_until("the full copy", || pasted("text/html").is_some());
    assert!(pasted("text/html").unwrap() == html.as_bytes());
    for name in ["UTF8_STRING", TEXT, "text/plain", "STRING"] {
        assert_eq!(pasted(name).as_deref(), Some(&b"two\ncells"[..]), "{name}");
    }
    assert_eq!(pasted("image/png"), None);
    assert_eq!(session.items().len(), 1);

    gnome.copy_text("next");
    session.wait_for_items(2);
    assert_eq!(pasted("UTF8_STRING").as_deref(), Some(&b"next"[..]));
}

#[test]
fn recognises_a_large_text_that_gnome_cut_short() {
    let session = Session::recording();
    let (app, private_app, gnome) = (session.app(), session.app(), session.app());
    let kept = |text: &str| {
        let kept = &text.as_bytes()[..4 * 1024 * 1024];
        assert!(std::str::from_utf8(kept).is_err());
        Copy::of(&[(TEXT, kept), ("UTF8_STRING", kept)])
    };
    let text = "नमस्ते दुनिया\n".repeat(150_000);
    app.copy_text(&text);
    session.wait_for_items(1);
    app.close();
    gnome.copy(kept(&text));
    wait_until("the whole text", || {
        paste(&session.display, TEXT).is_some_and(|pasted| pasted == text.as_bytes())
    });
    assert_eq!(session.items().len(), 1);

    session.change_settings(|s| s.private = true);
    let private = "गुप्त बातें\n".repeat(200_000);
    private_app.copy_text(&private);
    settle();
    session.change_settings(|s| s.private = false);
    private_app.close();
    gnome.copy(kept(&private.replace('\n', "\r\n")));
    settle();
    assert_eq!(session.items().len(), 1);
}

#[test]
fn puts_the_copy_back_when_nothing_else_offers_it() {
    let session = Session::recording();
    let app = session.app();
    app.copy_text("kept");
    session.wait_for_items(1);
    app.close();
    wait_until("the copy", || {
        paste(&session.display, "UTF8_STRING").as_deref() == Some(b"kept")
    });
}

#[test]
fn a_cleared_copy_returns_only_when_it_is_copied_again() {
    let session = Session::recording();
    let (app, gnome) = (session.app(), session.app());
    app.copy(leftover("same"));
    session.wait_for_items(1);
    session.store().clear().unwrap();
    app.copy(leftover("same"));
    session.wait_for_items(1);

    session.store().clear().unwrap();
    app.close();
    gnome.copy(leftover("same"));
    settle();
    assert!(session.items().is_empty());
}

#[test]
fn a_paste_after_a_stalled_one_is_complete() {
    let session = Session::recording();
    let app = session.app();
    let text: String = (0..200_000).map(|i| format!("{i} ")).collect();
    app.copy_text(&text);
    session.wait_for_items(1);
    app.close();
    wait_until("the copy", || paste(&session.display, TEXT).is_some());
    let pasted = paste_after_a_stall(&session.display, TEXT).unwrap();
    assert!(pasted == text.as_bytes());
}

#[test]
fn a_kill_during_a_save_damages_nothing() {
    let mut session = Session::recording();
    let app = session.app();
    app.copy(Copy::of(&[
        ("UTF8_STRING", b"earlier"),
        ("text/html", b"<p>earlier"),
    ]));
    session.wait_for_items(1);
    for round in 0..8 {
        let text = format!("{round} {}", "0123456789abcde\n".repeat(1_500_000));
        app.copy_text(&text);
        std::thread::sleep(Duration::from_millis(40 * round));
        session.kill_recorder();

        let db = rusqlite::Connection::open(session.database()).unwrap();
        let check = |sql: &str| db.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(check("PRAGMA integrity_check"), "ok");

        session.start_recorder();
        let newest = || session.items().remove(0);
        wait_until("the copy being saved", || {
            newest().text.starts_with(&format!("{round} "))
        });
        assert!(session.formats(&newest()) == [format(TEXT, text.as_bytes())]);
        let first = session.items().pop().unwrap();
        assert_eq!(
            session.formats(&first),
            [format(TEXT, b"earlier"), format("text/html", b"<p>earlier")]
        );
    }
}

#[test]
fn only_one_recorder_runs() {
    let session = Session::recording();
    let second = session.command().output().unwrap();
    assert!(!second.status.success());
}

#[test]
fn puts_a_picked_item_on_the_clipboard() {
    let session = Session::recording();
    let app = session.app();
    let formats: [(&str, &[u8]); 2] = [("UTF8_STRING", b"cell"), ("text/html", b"<b>cell</b>")];
    app.copy(Copy::of(&formats));
    let picked = session.wait_for_items(1)[0].id;
    app.copy_text("newer");
    session.wait_for_items(2);

    assert_eq!(session.ask(&format!("copy {picked}")), "ok");
    assert_eq!(paste(&session.display, TEXT).unwrap(), b"cell");
    let html = paste(&session.display, "text/html").unwrap();
    assert_eq!(html, b"<b>cell</b>");
    wait_until("the current item", || {
        session.store().current().unwrap() == Some(picked)
    });
    assert_eq!(session.texts(), ["newer", "cell"]);

    assert_eq!(session.ask(&format!("copy-plain {picked}")), "ok");
    assert_eq!(paste(&session.display, TEXT).unwrap(), b"cell");
    assert_eq!(paste(&session.display, "text/html"), None);

    session.store().remove(picked).unwrap();
    assert_eq!(session.ask(&format!("copy {picked}")), "gone");
    assert_eq!(session.ask("copy 99"), "gone");
    assert_eq!(session.ask("delete 1"), "unknown");
    app.copy_text("the last one");
    session.wait_for_items(2);
    let newest = session.items()[0].id;
    wait_until("the newest copy", || {
        session.store().current().unwrap() == Some(newest)
    });
}

#[test]
fn on_wayland_it_answers_once_gnome_took_a_picked_item_over() {
    let mut session = Session::new();
    session.kind = "wayland";
    session.start_recorder();
    let app = session.app();
    app.copy_text("picked");
    let picked = session.wait_for_items(1)[0].id;
    app.copy_text("newer");
    session.wait_for_items(2);

    std::thread::scope(|scope| {
        let answer = scope.spawn(|| session.ask(&format!("copy {picked}")));
        wait_until("the picked item", || {
            session.store().current().unwrap() == Some(picked)
        });
        std::thread::sleep(Duration::from_millis(100));
        assert!(!answer.is_finished());
        let asked = Instant::now();
        assert!(paste(&session.display, "TARGETS").is_some());
        assert_eq!(answer.join().unwrap(), "ok");
        assert!(asked.elapsed() < Duration::from_millis(500));
    });
}

#[test]
fn a_copy_on_its_way_does_not_replace_a_picked_item() {
    let session = Session::recording();
    let app = session.app();
    app.copy_text("picked");
    let picked = session.wait_for_items(1)[0].id;
    let large = "x".repeat(2_000_000);
    let formats: [(&str, &[u8]); 2] = [("UTF8_STRING", large.as_bytes()), ("text/html", b"<b>")];
    app.copy(Copy::of(&formats).slowly(Duration::from_millis(60)));
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(session.items().len(), 1);

    assert_eq!(session.ask(&format!("copy {picked}")), "ok");
    let items = session.wait_for_items(2);
    assert_eq!(session.formats(&items[0]), [format(TEXT, large.as_bytes())]);
    settle();
    assert_eq!(paste(&session.display, TEXT).unwrap(), b"picked");
    assert_eq!(session.store().current().unwrap(), Some(picked));
}

#[test]
fn a_closing_app_does_not_replace_a_picked_item() {
    let session = Session::recording();
    let app = session.app();
    app.copy_text("picked");
    let picked = session.wait_for_items(1)[0].id;
    app.copy_text("the app's last copy");
    session.wait_for_items(2);
    app.close();
    assert_eq!(session.ask(&format!("copy {picked}")), "ok");
    settle();
    assert_eq!(paste(&session.display, TEXT).unwrap(), b"picked");
    assert_eq!(session.store().current().unwrap(), Some(picked));
}
