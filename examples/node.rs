//! One computer without a screen, driven by lines on its input. For testing connections:
//! `node ADDRESS NAME`, then show, new, join CODE, list, devices, drop NAME, see PROJECT, event PROJECT NAME, hurry.
use pspsps::core::{Event, Place, Store, now};
use pspsps::link::{Link, code};
use pspsps::settings::Settings;
use std::io::{BufRead, Write};
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let address = args[0].parse().unwrap();
    let root = pspsps::app::root();
    let store = Arc::new(Store::open(&root).unwrap());
    let link = Link::new(store.clone(), Arc::new(Settings::open(&root)), args[1].clone());
    link.update_at(Some(address));
    let say = |text: String| {
        println!("{text}");
        std::io::stdout().flush().unwrap();
    };
    say("ready".into());
    let is_on = |machine: &str| machine.is_empty() || link.devices.is_online(machine);
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (word, rest) = line.trim_end().split_once(' ').unwrap_or((line.trim_end(), ""));
        match word {
            "show" => say(link.show_code(address).map_or("null".into(), |c| code::grouped(&c))),
            "new" => {
                say(format!("new {}", link.pairing.new_device().unwrap_or("none".into())));
                link.stop_showing();
            }
            "join" => say(link.join(rest).map_or_else(|e| format!("no: {e}"), |n| format!("joined {n}"))),
            "list" => {
                let mut all: Vec<String> = store.visible().iter()
                    .map(|s| format!("{}|{}|{}|{}", if s.is_here() { "me" } else { &s.machine }, s.project, old_label(s), if is_on(&s.machine) { "on" } else { "off" })).collect();
                all.sort();
                say(all.join(";;"));
            }
            "devices" => {
                let mark = |n: &str| if link.devices.is_refused(n) { "!" } else if link.devices.is_online(n) { "+" } else { "-" };
                let mut all: Vec<String> = link.devices.names().iter().map(|n| format!("{n}{}", mark(n))).collect();
                all.sort();
                say(all.join(";;"));
            }
            "drop" => {
                link.disconnect(rest);
                say("ok".into());
            }
            "see" => {
                store.visible().iter().filter(|s| s.project == rest).for_each(|s| store.acknowledge(s, true));
                link.hurry();
                say("ok".into());
            }
            "event" => {
                let (project, name) = rest.split_once(' ').unwrap();
                let event = Event { session: project.into(), project: project.into(), name: name.into(), tool: "Bash".into(), kind: "default".into(), time: now(), ..Event::default() };
                store.record(&event, &Place::default(), "");
                link.hurry();
                say("ok".into());
            }
            _ => {
                link.hurry();
                say("ok".into());
            }
        }
        link.update_at(Some(address));
    }
}

/// What version 2 says about a session, so that the tests can compare them.
fn old_label(s: &pspsps::core::Session) -> String {
    if s.failed() { "stopped by an error".into() } else { format!("{}{}", s.status().word(), if s.jobs && s.needs.is_empty() { ", job still running" } else { "" }) }
}
