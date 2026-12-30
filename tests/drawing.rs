//! Draws the window at every stage. Set PSPSPS_PICTURES to a folder to look at the results.
use pspsps::page::{Page, Painter, Press, SpokenKind, Stage};
use pspsps::panel::{Kind, Move, Panel, Section, Setting};
use pspsps::watch::Action;

#[test]
fn every_stage_draws() {
    let mut painter = Painter::default();
    let folder = std::env::var("PSPSPS_PICTURES").ok();
    let page = |stage| Page::new(stage);
    let code = "4K7QX2M9TB".to_owned();
    for (name, page) in [
        ("showing", Page { code: code.clone(), seconds_left: 581, hover: Some(1), ..page(Stage::Showing) }),
        ("ended", Page { code: code.clone(), ..page(Stage::Ended) }),
        ("entering", Page { code: "4K7Q".into(), ..page(Stage::Entering) }),
        ("wrong", Page { code: code.clone(), is_wrong: true, text: "The other computer didn't answer. Check that it is awake and still shows the code, and that Tailscale is connected on both.".into(), ..page(Stage::Entering) }),
        ("connected", Page { text: "Someone’s MacBook Pro (نام)".into(), ..page(Stage::Connected) }),
        ("welcome", Page { focus: Some(1), ..page(Stage::Welcome) }),
        ("tailscale", page(Stage::NoTailscale)),
        ("cant-listen", page(Stage::CantListen)),
        ("set-up", page(Stage::SetUp)),
        ("move-first", page(Stage::MoveFirst)),
        ("elsewhere", Page { text: "DESKTOP-4F7K2QZ".into(), ..page(Stage::Elsewhere) }),
        ("phone-steps", page(Stage::PhoneSteps)),
        ("phone-keys", Page { keys: ["uQiRzpo4DXghDmr9QzzfQu27cmVRsG".into(), "azGDORePK8".into()], field: 1, ..page(Stage::PhoneKeys) }),
        ("phone-wrong", Page { keys: ["uQiRzpo4DXghDmr9QzzfQu27cmVRsG".into(), "azGDORePK8gMaC0QOYAMyEEuzJnyUi".into()], is_wrong: true, text: "Pushover says: application token is invalid.".into(), ..page(Stage::PhoneKeys) }),
        ("connecting", page(Stage::Connecting)),
        ("disconnecting", Page { text: "DESKTOP-4F7K2QZ".into(), ..page(Stage::Disconnecting) }),
        ("removing", page(Stage::Removing)),
        ("updating", Page { text: "3.8.0".into(), ..page(Stage::Updating) }),
        ("installing", Page { text: "3.8.0".into(), ..page(Stage::Installing) }),
        ("problem", Page { text: "Something specific.".into(), ..page(Stage::Problem) }),
        ("calling", Page { code, ..page(Stage::Calling) }),
    ] {
        for (dark, scale) in [(false, 1.0), (true, 2.0), (true, 1.0), (false, 1.25)] {
            let picture = painter.draw(&page, scale, dark);
            assert_eq!(picture.width(), (540.0 * scale) as u32);
            if let Some(folder) = &folder {
                picture.save_png(format!("{folder}/{name}-{}-{scale}.png", if dark { "dark" } else { "light" })).unwrap();
            }
        }
    }
}

#[test]
fn typing_a_code() {
    let mut page = Page::new(Stage::Entering);
    assert_eq!(page.main_button().map(|b| (b.press, b.is_enabled)), Some((Press::Connect, false)));
    assert!(!page.type_text("4k7q"));
    page.delete();
    assert_eq!(page.code, "4K7");
    assert!(page.paste(" 4K7QX-2M9TB "));
    assert_eq!(page.code, "4K7QX2M9TB");
    assert!(page.main_button().unwrap().is_enabled);
    assert!(!page.type_text("a"), "typing when full starts again");
    assert_eq!(page.code, "A");
    assert!(!page.paste("—"), "nothing useful was copied");
    assert_eq!(page.code, "A");
    // Tab goes from the boxes to Cancel, Connect and back.
    let (left, right) = if cfg!(windows) { (1, 0) } else { (0, 1) };
    let stops: Vec<_> = (0..3).map(|_| { page.next_focus(false); page.focus }).collect();
    assert_eq!(stops, [Some(left), Some(right), None]);
    page.next_focus(true);
    assert_eq!(page.focus, Some(right));
}

#[test]
fn buttons_are_where_they_look() {
    let page = Page { code: "4K7QX2M9TB".into(), ..Page::new(Stage::Showing) };
    let (left, right) = if cfg!(windows) { (1, 0) } else { (0, 1) };
    assert_eq!(page.button_at(200.0, 268.0), Some(left));
    assert_eq!(page.button_at(340.0, 268.0), Some(right));
    assert_eq!(page.button_at(270.0, 150.0), None);
    let calling = Page::new(Stage::Calling);
    assert_eq!(calling.button_at(if cfg!(windows) { 200.0 } else { 340.0 }, 268.0), None, "nothing to press while connecting");
}

fn sections() -> Vec<Section> {
    let sounds = |at| {
        let names = ["My pspsps", "My pspsps short", "Pspsps", "Purr", "No sound"];
        let mut options: Vec<_> = names.iter().map(|n| (n.to_string(), Action::Sound("on", "key", Some(n.to_string())))).collect();
        options.push(("Add your own…".into(), Action::SoundFolder));
        Kind::Choice { options, at: Some(at) }
    };
    let switch = |label, on| Setting::new(label, Kind::Switch(on, Action::Flip(label)));
    let either = |label, yes: &str, no: &str| Setting::new(label, Kind::Either { options: vec![(yes.into(), Action::Set(label, true)), (no.into(), Action::Set(label, false))], at: 0 });
    vec![
        Section { title: "Alerts", settings: vec![
            Setting::new("When Claude needs me", sounds(0)), Setting::new("When Claude is done", sounds(3)),
            switch("Remind me after 5 and 15 minutes", true), switch("Show a notification too", false), switch("Include other computers", true),
        ] },
        Section { title: "Look", settings: vec![either("Show as", "Cat", "Circle"), switch("Pulse while Claude works", true), either("When sessions differ, show", "Done", "Working")] },
        Section { title: "Computers", settings: vec![
            Setting { note: "connected".into(), ..Setting::new("DESKTOP-4F7K2QZ", Kind::Button("Disconnect…", Action::AskDisconnect("PC".into()))) },
            Setting::new("Connect another computer", Kind::Button("Connect…", Action::Connect)),
        ] },
        Section { title: "General", settings: vec![switch("Start at login", true), Setting::new("Pspsps 3.3.0", Kind::Button("Remove…", Action::Remove))] },
    ]
}

#[test]
fn the_settings_draw() {
    let (mut painter, folder) = (Painter::default(), std::env::var("PSPSPS_PICTURES").ok());
    let plain = Panel::new(sections());
    let (mut focused, mut open) = (Panel::new(sections()), Panel::new(sections()));
    (0..3).for_each(|_| drop(focused.key(Move::Next)));
    assert!(open.click(450.0, 40.0).is_none());
    for (name, panel, dark, scale) in [("plain", &plain, false, 1.0), ("plain", &plain, true, 2.0), ("focus", &focused, true, 1.0), ("open", &open, false, 2.0), ("open", &open, true, 1.0)] {
        let size = ((540.0 * scale) as u32, (panel.height() * scale) as u32);
        let picture = panel.draw(&mut painter, size, scale, dark);
        assert_eq!((picture.width(), picture.height()), size);
        if let Some(folder) = &folder {
            picture.save_png(format!("{folder}/settings-{name}-{}-{scale}.png", if dark { "dark" } else { "light" })).unwrap();
        }
    }
}

#[test]
fn using_the_settings() {
    let mut p = Panel::new(sections());
    // A list opens over its own button, and a click elsewhere only closes it.
    assert_eq!(p.click(450.0, 40.0), None);
    assert_eq!(p.click(20.0, 400.0), None);
    assert_eq!(p.click(20.0, 400.0), None);
    assert_eq!(p.click(450.0, 40.0), None);
    assert_eq!(p.click(450.0, 40.0 + 60.0), Some(Action::Sound("on", "key", Some("Pspsps".into()))));
    // A switch works along its whole row, a button only where it is.
    assert_eq!(p.click(150.0, 20.0 + 2.5 * 38.0), Some(Action::Flip("Remind me after 5 and 15 minutes")));
    let end = p.height();
    assert_eq!(p.click(150.0, end - 30.0), None);
    assert_eq!(p.click(470.0, end - 38.0), Some(Action::Remove));
    // Either half does what it says, also when it is chosen already.
    let look = 20.0 + 5.0 * 38.0 + 25.0 + 19.0;
    assert_eq!(p.click(390.0, look), Some(Action::Set("Show as", true)));
    assert_eq!(p.click(480.0, look), Some(Action::Set("Show as", false)));

    // The same with the keyboard.
    let mut p = Panel::new(sections());
    assert_eq!([Move::Next, Move::Press, Move::Down, Move::Press].map(|m| p.key(m)).last().unwrap().as_ref(), Some(&Action::Sound("on", "key", Some("My pspsps short".into()))));
    p.key(Move::Press);
    assert!(p.close_list() && !p.close_list());
    (0..5).for_each(|_| drop(p.key(Move::Next)));
    assert_eq!(p.key(Move::Right), Some(Action::Set("Show as", false)));
    assert_eq!(p.key(Move::Press), Some(Action::Set("Show as", false)), "the other one");

    // On a small screen, the keyboard brings what it reaches into view.
    p.set_shown(300.0);
    assert!(!p.scroll_by(-50.0));
    (0..6).for_each(|_| drop(p.key(Move::Next)));
    assert!(!p.scroll_by(500.0) || p.scroll_by(-500.0));
    assert!(!p.update(sections()), "nothing new");
}

#[test]
fn screen_readers_hear_everything() {
    let mut p = Panel::new(sections());
    let parts = p.spoken();
    let mut ids: Vec<u64> = parts.iter().map(|s| s.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), parts.len(), "every part has its own number");
    let say = |id| parts.iter().find(|s| s.id == id).map(|s| s.label.clone()).unwrap();
    assert_eq!((say(0), say(800), say(1100)), ("When Claude needs me".into(), "Disconnect DESKTOP-4F7K2QZ, connected".into(), "Remove Pspsps 3.3.0".into()));
    assert_eq!(p.press_spoken(200), Some(Action::Flip("Remind me after 5 and 15 minutes")));
    assert_eq!(p.press_spoken(0), None);
    assert_eq!(p.spoken().len(), parts.len() + 6, "the open list");
    assert_eq!(p.press_spoken(6), Some(Action::SoundFolder));
    assert_eq!(p.press_spoken(9900), None);

    let page = Page { code: "4K7Q".into(), ..Page::new(Stage::Entering) };
    assert!(page.spoken_parts().iter().any(|s| matches!(&s.kind, SpokenKind::Field(code) if code == "4K7Q")));
    assert_eq!(page.spoken_focus(), Some(pspsps::page::BOXES));
}

#[test]
fn return_never_does_what_cannot_be_undone() {
    for stage in [Stage::Disconnecting, Stage::Removing] {
        let page = Page::new(stage);
        assert_eq!(page.default_button().map(|i| page.buttons()[i].press), Some(Press::Cancel));
    }
    assert_eq!(Page::new(Stage::Connecting).default_button(), Some(2));
}

#[test]
fn pasting_the_keys() {
    let mut page = Page::new(Stage::PhoneKeys);
    let (user, app) = ("uQiRzpo4DXghDmr9QzzfQu27cmVRsG", "azGDORePK8gMaC0QOYAMyEEuzJnyUi");
    assert!(!page.paste(&format!(" {user}\n")) && page.field == 1, "on to the second one");
    assert!(!page.main_button().unwrap().is_enabled);
    assert!(!page.paste(app), "the user starts the call");
    assert_eq!(page.keys, [user, app]);
    assert!(page.main_button().unwrap().is_enabled);
    assert!(page.spoken_parts().iter().all(|s| !matches!(&s.kind, SpokenKind::Field(text) if text.contains("zpo4"))), "not read out in full");
    // Around with the Tab key: the second field, the buttons, and the first field again.
    let (left, right) = if cfg!(windows) { (1, 0) } else { (0, 1) };
    let stops: Vec<_> = (0..4).map(|_| { page.next_focus(false); (page.focus, page.field) }).collect();
    assert_eq!(stops, [(Some(left), 1), (Some(right), 1), (None, 0), (None, 1)]);
    page.next_focus(true);
    assert_eq!((page.focus, page.field), (None, 0));
    page.delete();
    assert_eq!(page.keys[0].len(), 29);
}
