//! The rules that every version of Pspsps must follow.
use pspsps::core::*;
use pspsps::link::code;
use serde_json::json;
use std::net::Ipv4Addr;

/// Each step is "event|tool|agent|kind".
fn run(steps: &[&str]) -> Session {
    let (mut s, mut clock) = (None, 1000.0);
    for step in steps {
        let p: Vec<&str> = step.split('|').chain(["", "", "", ""]).collect();
        clock += 1.0;
        let e = Event { session: "x".into(), name: p[0].into(), project: "p".into(), tool: p[1].into(), agent: p[2].into(), kind: p[3].into(), time: clock, ..Event::default() };
        s = Some(apply(&e, s.as_ref(), clock));
    }
    s.unwrap()
}

#[test]
fn statuses() {
    use Status::*;
    const P: &str = "UserPromptSubmit|||default";
    const ASK: &str = "PermissionRequest|Bash||default";
    for (what, steps, wanted) in [
        ("start", &["SessionStart|||startup"][..], Idle),
        ("prompt", &[P], Working),
        ("permission", &[P, ASK], Needs),
        ("approved", &[P, ASK, "PostToolUse|Bash"], Working),
        ("another tool finishing keeps red", &[P, ASK, "PostToolUse|Read"], Needs),
        ("a subagent finishing keeps red", &[P, ASK, "PostToolUse|Bash|a1"], Needs),
        ("a batch clears", &[P, ASK, "PostToolBatch"], Working),
        ("auto mode doesn't ask", &[P, "PermissionRequest|Bash||auto"], Working),
        ("a question in auto mode", &[P, "PreToolUse|AskUserQuestion||auto"], Needs),
        ("answered", &[P, "PreToolUse|AskUserQuestion", "PostToolUse|AskUserQuestion"], Working),
        ("other tools don't matter", &[P, "PreToolUse|Bash"], Working),
        ("notice", &[P, "Notification|||permission_prompt"], Needs),
        ("denied", &[P, ASK, "PermissionDenied|Bash"], Working),
        ("elicitation", &[P, "Elicitation"], Needs),
        ("elicitation answered", &[P, "Elicitation", "ElicitationResult"], Working),
        ("stop", &[P, "Stop"], Done),
        ("idle notice keeps green", &[P, "Stop", "Notification|||idle_prompt"], Done),
        ("missed interrupt", &[P, "Notification|||idle_prompt"], Idle),
        ("late subagent", &[P, "Stop", "PostToolUse|Bash|a1"], Done),
        ("interrupt", &[P, "Interrupt"], Idle),
        ("error", &[P, "StopFailure"], Needs),
        ("compact", &[P, "SessionStart|||compact"], Working),
        ("unknown event", &[P, "SomethingNew"], Working),
    ] {
        assert_eq!(run(steps).status(), wanted, "{what}");
    }
    assert!(run(&[P, "StopFailure"]).failed());
    assert!(run(&[P, "SessionEnd|||clear"]).ended);
    assert!(run(&[P, "Stop", "SessionEnd|||other"]).closed);
    // Late events are ignored.
    let done = run(&[P, "Stop"]);
    let late = Event { session: "x".into(), name: "PostToolUse".into(), tool: "Bash".into(), time: done.event_time - 0.5, ..Event::default() };
    assert_eq!(apply(&late, Some(&done), done.updated).status(), Done);
    // Seen.
    assert_eq!(acknowledge(&done, false).status(), Idle);
    assert_eq!(acknowledge(&run(&[P, ASK]), false).status(), Needs);
    assert_eq!(acknowledge(&run(&[P, ASK]), true).status(), Working);
    // Order.
    assert_eq!(overall([Working, Done], true), Done);
    assert_eq!(overall([Working, Done], false), Working);
    assert_eq!(overall([Working, Needs, Done], false), Needs);
    assert_eq!(overall([], true), Idle);
}

#[test]
fn tidying() {
    let place = Place { pid: 7, ..Place::default() };
    let s = |base, age: f64, pid| Session { base, updated: 1e6 - age, place: Place { pid, ..place.clone() }, ..Session::new("x") };
    let gone = |_: &Place| false;
    let broken = prune(&Session { heard: 1e6 - 5.0, ..s(Status::Working, 5.0, 7) }, 1e6, gone).unwrap();
    assert!(broken.closed && broken.failed() && broken.label() == "stopped (Claude Code quit)", "its program quit in the middle");
    let late = apply(&Event { session: "x".into(), name: "SessionEnd".into(), kind: "other".into(), time: 2e6, ..Event::default() }, Some(&broken), 1e6 + 1.0);
    assert!(late.ended && !late.failed(), "it said goodbye, only late");
    let app = Session { place: Place { pid: 7, entry: "claude-desktop".into(), ..Place::default() }, heard: 1e6, ..s(Status::Working, 5.0, 7) };
    assert!(prune(&app, 1e6, gone).is_none(), "the Claude app ends programs when it likes");
    assert!(prune(&s(Status::Done, 1.0, 7), 1e6, gone).unwrap().closed, "still shows green");
    assert!(prune(&s(Status::Working, 1.0, 7), 1e6, |_| true).is_some());
    assert!(prune(&s(Status::Working, 13.0 * 3600.0, 0), 1e6, gone).is_none(), "silent for too long");
    assert!(prune(&s(Status::Idle, 13.0 * 3600.0, 0), 1e6, gone).is_some());
    assert!(prune(&s(Status::Idle, 25.0 * 3600.0, 0), 1e6, gone).is_none());
    assert!(prune(&Session { ended: true, ..s(Status::Idle, 901.0, 0) }, 1e6, gone).is_none());
    assert!(prune(&Session { machine: "PC".into(), ..s(Status::Working, 1e5, 7) }, 1e6, gone).is_some(), "not ours to tidy");
}

#[test]
fn hooks_are_read() {
    let data = json!({"session_id": "abc", "hook_event_name": "Stop", "cwd": "/home/me/my project/", "permission_mode": "default",
        "background_tasks": [{"status": "done"}, {"status": "running"}]}).to_string();
    let e = event_from_hook(&data, 5.0).unwrap();
    assert_eq!((e.session.as_str(), e.name.as_str(), e.project.as_str(), e.jobs, e.time), ("abc", "Stop", "my project", true, 5.0));
    assert!(event_from_hook("not json", 1.0).is_none());
    assert!(event_from_hook("{\"session_id\": 5}", 1.0).is_none());
}

#[test]
fn questions_at_the_end() {
    for asks in [
        "All tracked changes are committed.\n\nShould I push the 5 commits in `shop-search` and the 1 commit in `shop-site` to `main` on GitHub?",
        "Done.\n\n**Want me to push?**",
        "Should I push? If not, I'll leave them here.",
        "Which one do you want?\n\n1. The fast one\n2. The small one",
        "Which one do you want?\n- The fast one\n- The small one",
        "Two things to settle:\n- Is the repo public?\n- Who reads it?",
        "Shall I run this?\n\n```sh\ngit push\n```",
        "I can do either (or should I wait?)",
        "Let me know which one you prefer.",
        "ادامه بدهم؟",
        "要推送吗？",
        "Should I push?\r\n",
    ] {
        assert!(question_in(asks).is_some(), "{asks}");
    }
    for calm in [
        "",
        "All tests pass.",
        "Should I push? I wasn't sure, so I looked.\n\nThe repo is private and everything is pushed.",
        "Why did it fail? The key was old.",
        "The page is at https://example.com/?a=b and works.",
        "The button now says \"Are you sure?\"",
        "I changed the pattern to `colou?r`.",
        "Fixed.\n\n```js\nconst ok = a ? b : c // really?\n```",
        "Is there anything else you'd like me to change?",
        "Let me know if you want changes.",
        "| Question | Answer |\n|---|---|\n| Is it fast? | Yes |",
    ] {
        assert!(question_in(calm).is_none(), "{calm}");
    }

    for (answer, wanted) in [
        ("Done.\n\nShould I push the 5 commits in `shop-search` to `main`?", "Should I push the 5 commits in shop-search to main?"),
        ("**Want me to [push](https://example.com/?a=b)?** If not, I'll wait.", "Want me to push?"),
        ("Two things:\n- Is the repo public?\n- Who reads `a?b`?", "Is the repo public? Who reads a?b?"),
        ("1. Which one?\n\n   - A\n   - B", "Which one?"),
        ("An odd ` mark. Shall I go on?", "Shall I go on?"),
        ("ادامه بدهم؟", "ادامه بدهم؟"),
    ] {
        assert_eq!(question_in(answer).as_deref(), Some(wanted));
    }
    let long = question_in(&format!("Should I {}?", "really ".repeat(60))).unwrap();
    assert!(long.chars().count() <= 201 && long.ends_with("really…"));

    let stop = |answer: &str| event_from_hook(&json!({"session_id": "x", "hook_event_name": "Stop", "last_assistant_message": answer}).to_string(), 2000.0).unwrap();
    let asked = apply(&stop("Should I push?"), Some(&run(&["UserPromptSubmit|||default"])), 2000.0);
    assert_eq!((asked.status(), asked.label().as_str(), asked.question.as_str()), (Status::Needs, "has a question", "Should I push?"));
    let again = apply(&Event { time: 2100.0, ..stop("Or wait?") }, Some(&asked), 2100.0);
    assert_eq!((asked.since, again.since), (2000.0, 2100.0), "waiting counts from the newest question");
    assert!(acknowledge(&asked, true).question.is_empty(), "an answered question is not kept");
    assert_eq!(acknowledge(&asked, false).status(), Status::Needs, "looking at the list is no answer");
    assert_eq!(acknowledge(&asked, true).status(), Status::Idle, "opening the session is");
    let next = |name: &str, tool: &str, s: &Session| apply(&Event { session: "x".into(), name: name.into(), tool: tool.into(), kind: "other".into(), time: 2001.0, ..Event::default() }, Some(s), 2001.0);
    assert_eq!(next("UserPromptSubmit", "", &asked).status(), Status::Working);
    assert_eq!(next("PostToolUse", "Bash", &asked).status(), Status::Working, "it went on by itself");
    assert_eq!(next("Notification", "", &asked).status(), Status::Needs);
    assert_eq!(apply(&stop("Pushed."), Some(&asked), 2000.0).status(), Status::Done);
    // Its program quits after the question: nothing broke.
    let terminal = Session { place: Place { pid: 7, ..Place::default() }, ..asked.clone() };
    let app = Session { place: Place { pid: 7, entry: "claude-desktop".into(), ..Place::default() }, ..asked };
    for (s, wanted) in [(terminal, Status::Idle), (app, Status::Needs)] {
        for after in [next("SessionEnd", "", &s), prune(&s, 2001.0, |_| false).unwrap()] {
            assert!(after.closed && !after.failed());
            assert_eq!(after.status(), wanted);
        }
    }
}

#[test]
fn codes() {
    let address = Ipv4Addr::new(100, 112, 216, 21);
    let new = code::make(address);
    assert_eq!(new.len(), 10);
    assert_eq!(code::address(&code::grouped(&new).to_lowercase()), Some(address));
    assert_ne!(new, code::make(address), "each code has its own secret");
    assert_eq!(code::normal("ab-o i"), "AB01");
    for bad in ["", "hello", "0123456789A", "UUUUUUUUUU", "۰۱۲۳۴۵۶۷۸۹"] {
        assert_eq!(code::address(bad), None, "{bad}");
    }
}

#[test]
fn base64() {
    use pspsps::sounds::{decode, encode};
    for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
        assert_eq!(encode(plain.as_bytes()), coded);
        assert_eq!(decode(coded).unwrap(), plain.as_bytes());
    }
    let all: Vec<u8> = (0..=255).collect();
    assert_eq!(decode(&encode(&all)).unwrap(), all);
    assert_eq!(decode("Zg=!"), None);
}

#[test]
fn storing() {
    let root = std::env::temp_dir().join(format!("pspsps-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let store = Store::open(&root).unwrap();
    let event = |name: &str, time| Event { session: "s1".into(), name: name.into(), project: "site".into(), time, ..Event::default() };
    store.record(&event("UserPromptSubmit", 10.0), &Place { pid: 42, app: "term".into(), folder: "/home/me/site".into(), ..Place::default() }, "session_01Ab");
    store.record(&event("Stop", 11.0), &Place::default(), "session_01Ab");
    let mine = store.visible();
    assert_eq!((mine.len(), mine[0].status(), mine[0].place.pid, mine[0].place.app.as_str()), (1, Status::Done, 42, "term"));

    // What goes to another computer and comes back.
    let out = store.outgoing("Mac", false);
    assert_eq!(out["sessions"][0]["project"], "site");
    assert_eq!(out["sessions"][0]["remote"], "session_01Ab");
    assert!(!out.to_string().contains("/home/me") && out["sessions"][0].get("pid").is_none(), "only what the other side needs");
    store.incoming(&json!({"sessions": [{"id": "m1", "project": "app", "base": "done", "needs": [], "eventTime": 5.5}], "seen": [{"id": "s1", "eventTime": 11.0}]}), "Mac");
    let all = store.visible();
    assert_eq!(all.iter().find(|s| s.is_here()).unwrap().status(), Status::Idle, "seen there is seen here");
    let theirs = all.iter().find(|s| !s.is_here()).unwrap().clone();
    store.acknowledge(&theirs, true);
    assert_eq!(store.outgoing("Mac", false)["seen"][0]["id"], "m1");
    assert!(store.outgoing("Other", false)["seen"].as_array().unwrap().is_empty());
    // Hearing the same thing again doesn't bring the colour back; something new does.
    store.incoming(&json!({"sessions": [{"id": "m1", "project": "app", "base": "done", "needs": [], "eventTime": 5.5}]}), "Mac");
    assert_eq!(store.visible().iter().find(|s| !s.is_here()).unwrap().status(), Status::Idle);
    store.incoming(&json!({"sessions": [{"id": "m1", "project": "app", "base": "working", "needs": ["main/Bash"], "eventTime": 6.5}]}), "Mac");
    assert_eq!(store.visible().iter().find(|s| !s.is_here()).unwrap().status(), Status::Needs);
    store.keep_only(&[]);
    assert_eq!(store.visible().len(), 1);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn ids_are_safe() {
    assert_eq!(safe_id("b2ddd9ea-4bfb-483a"), "b2ddd9ea-4bfb-483a");
    for bad in ["", "-p", "a b", "a;b", "a/b", "$(x)", "a\nb", "é", &"x".repeat(101)] {
        assert_eq!(safe_id(bad), "", "{bad}");
    }
}

#[test]
fn where_a_click_leads() {
    use pspsps::watch::{Way, way};
    let place = |entry: &str| Place { pid: 7, entry: entry.into(), folder: "/home/me/site".into(), ..Place::default() };
    let s = Session { id: "abc-1".into(), place: place("cli"), ..Session::default() };
    let to = |s: &Session, alive| way(s, |_| alive);
    assert_eq!(to(&s, true), Way::Show(s.place.clone()), "an open session is never opened twice");
    assert_eq!(to(&s, false), Way::Resume(s.place.clone(), "abc-1".into()));
    let closed = Session { closed: true, ..s.clone() };
    assert_eq!(to(&closed, true), Way::Resume(s.place.clone(), "abc-1".into()));
    let unknown = Session { place: Place::default(), ..s.clone() };
    assert_eq!(to(&unknown, false), Way::Show(Place::default()), "not certain that it has gone");
    let bad = Session { id: "a; rm -rf /".into(), closed: true, ..s.clone() };
    assert!(matches!(to(&bad, false), Way::Show(_)), "never a strange ID in a command");
    let app = Session { closed: true, place: place("claude-desktop"), ..s.clone() };
    assert!(matches!(to(&app, false), Way::Show(_)), "the Claude app looks after its own");
    let other = Session { machine: "PC".into(), ..s };
    assert_eq!(to(&other, false), Way::Elsewhere("PC".into(), false));
    let linked = Session { remote: "session_01Ab".into(), ..other };
    assert_eq!(to(&Session { closed: true, ..linked.clone() }, false), Way::Elsewhere("PC".into(), true));
    assert_eq!(to(&linked, false), Way::Link("session_01Ab".into()));
}

#[test]
fn a_closed_session_stays_for_an_hour() {
    let closed = acknowledge(&Session { id: "x".into(), base: Status::Done, closed: true, updated: 1000.0, ..Session::default() }, false);
    assert!(!closed.ended && closed.updated > 1000.0, "the hour starts when the user has seen it");
    assert!(prune(&closed, closed.updated + 3000.0, |_| false).is_some());
    assert!(prune(&closed, closed.updated + 3700.0, |_| false).is_none());
}

#[test]
fn what_the_list_says() {
    const P: &str = "UserPromptSubmit|||default";
    for (steps, wanted) in [
        (&[P, "PermissionRequest|Bash||default"][..], "wants to use Bash"),
        (&[P, "PermissionRequest|mcp__github__create_issue||default"], "wants to use create_issue"),
        (&[P, "PreToolUse|AskUserQuestion"], "has a question"),
        (&[P, "PermissionRequest|ExitPlanMode||default"], "has a plan to approve"),
        (&[P, "PermissionRequest|Bash||default", "Notification|||permission_prompt"], "wants to use Bash"),
        (&[P, "Notification|||permission_prompt"], "needs you"),
        (&[P, "StopFailure|||rate_limit"], "stopped (usage or rate limit)"),
        (&[P, "StopFailure|||something_new"], "stopped (error)"),
        (&[P, "StopFailure|||rate_limit", P], "working"),
    ] {
        assert_eq!(run(steps).label(), wanted);
    }
    assert_eq!([30.0, 61.0, 3600.0, 3900.0, 90000.0, 200000.0].map(how_long), ["", "1 min", "1 h", "1 h 5 min", "1 day", "2 days"]);
}

#[test]
fn times_and_silence() {
    // The user's message at 1001, a question at 1002, the answer at 1003.
    let s = run(&["UserPromptSubmit|||default", "PermissionRequest|Bash||default"]);
    assert_eq!((s.started, s.clock()), (1001.0, 1002.0), "waiting counts from the question");
    let s = run(&["UserPromptSubmit|||default", "PermissionRequest|Bash||default", "PostToolUse|Bash"]);
    assert_eq!(s.clock(), 1001.0, "working counts from the message");
    // A subagent's work doesn't change the status, but it is a sign of life.
    let s = run(&["UserPromptSubmit|||default", "PostToolUse|Read|a1"]);
    assert_eq!(s.heard, 1002.0);
    assert!(s.quiet(1002.0 + QUIET - 1.0).is_none() && s.quiet(1002.0 + QUIET + 1.0).is_some());
    assert!(run(&["UserPromptSubmit|||default", "Stop"]).quiet(1e9).is_none(), "only work can be stuck");
}

#[test]
fn names_stay_and_words_stay_here() {
    let read = |name: &str, more: &str| event_from_hook(&format!(r#"{{"session_id":"x","cwd":"/a/site","hook_event_name":"{name}"{more}}}"#), 1.0).unwrap();
    let e = read("UserPromptSubmit", r#","prompt":"Please  fix the login page\nso that it works on phones","session_title":"Login""#);
    let s = apply(&e, None, 5.0);
    assert_eq!((s.name.as_str(), s.topic.as_str()), ("Login", "Please fix the login page so…"));
    assert!(!serde_json::Value::Object(s.shared()).to_string().contains("fix the login"), "the words stay on this computer");
    let s = apply(&read("PostToolUse", ""), Some(&s), 6.0);
    assert_eq!(s.name, "Login", "other events don't say");
    let s = apply(&read("UserPromptSubmit", r#","prompt":"/compact""#), Some(&s), 7.0);
    assert_eq!((s.name.as_str(), s.topic.as_str()), ("", "Please fix the login page so…"));
    assert_eq!(read("StopFailure", r#","error":"billing_error""#).kind, "billing_error");
}

#[test]
fn when_a_limit_resets() {
    // Wednesday 30 December 2026, 1:10:30 in the afternoon.
    let now = Local { year: 2026, month: 12, day: 30, seconds: 13 * 3600 + 630 };
    let (m, h, d) = (60.0, 3600.0, 86400.0);
    for (words, wanted) in [
        ("You've hit your 5-hour limit · resets 3:45pm", Some(2.0 * h + 34.0 * m + 30.0)),
        ("You've hit your session limit · resets 3pm (America/Regina)", Some(h + 49.0 * m + 30.0)),
        ("Limit reached, resets at 3:45 PM", Some(2.0 * h + 34.0 * m + 30.0)),
        ("resets 12:30am", Some(11.0 * h + 19.0 * m + 30.0)),
        ("resets 1:10pm", Some(0.0)),
        ("resets 15:45", Some(2.0 * h + 34.0 * m + 30.0)),
        ("You've hit your weekly limit · resets Jan 3, 3pm", Some(4.0 * d + h + 49.0 * m + 30.0)),
        ("resets Dec 31 at 9am", Some(19.0 * h + 49.0 * m + 30.0)),
        ("resets Mon 9am", Some(5.0 * d - 4.0 * h - 10.5 * m)),
        ("API Error: Rate limit reached", None),
        ("429 Too Many Requests", None),
        ("The connection was reset by 3 servers", None),
        ("resets Jun 3, 3pm", None),
    ] {
        assert_eq!(resets_in(words, &now), wanted, "{words}");
    }
}

#[test]
fn after_a_usage_limit() {
    let limit = json!({"session_id": "x", "hook_event_name": "StopFailure", "error": "rate_limit", "last_assistant_message": "You've hit your 5-hour limit · resets 3:45pm"}).to_string();
    let stopped = apply(&event_from_hook(&limit, 2000.0).unwrap(), Some(&run(&["UserPromptSubmit|||default"])), 2000.0);
    assert!(stopped.failed() && stopped.back_at >= 2000.0 && stopped.back_at <= 2000.0 + 86400.0);
    let stopped = Session { back_at: 5000.0, ..stopped };
    let seen = acknowledge(&stopped, true);
    assert_eq!((seen.status(), seen.back_at), (Status::Idle, 5000.0), "still waiting");
    assert!(after_limit(&seen, 5100.0).is_none(), "Claude Code may go on by itself");
    let over = after_limit(&seen, 5200.0).unwrap();
    assert_eq!((over.status(), over.label().as_str(), over.seen), (Status::Done, "can continue", false));
    assert!(after_limit(&over, 9999.0).is_none());
    assert_eq!(acknowledge(&over, false).label(), "idle");
    let closed = Session { closed: true, updated: 1000.0, ..seen.clone() };
    assert!(prune(&closed, 90_000.0, |_| false).is_some(), "kept until then");
    // Claude Code's own news.
    let next = |s: &Session, name: &str, kind: &str| apply(&Event { session: "x".into(), name: name.into(), kind: kind.into(), tool: "Bash".into(), time: s.event_time + 1.0, ..Event::default() }, Some(s), 6000.0);
    let fired = next(&seen, "Notification", "quota_auto_resume_fired");
    assert_eq!((fired.status(), fired.can_go_on(), fired.back_at), (Status::Working, true, 0.0));
    assert!(!next(&fired, "PostToolUse", "").can_go_on(), "told once");
    assert_eq!(next(&stopped, "Notification", "quota_auto_resume_stale").label(), "can continue, press Enter there");
    assert_eq!(next(&stopped, "Notification", "quota_auto_resume_disabled").label(), "stopped (won't continue by itself after the usage limit)");
    // The user went on with another model, or Claude did without a word.
    for name in ["UserPromptSubmit", "PostToolUse"] {
        let s = next(&stopped, name, "default");
        assert_eq!((s.status(), s.back_at), (Status::Working, 0.0));
    }
}
