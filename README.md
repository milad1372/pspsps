![Pspsps: Claude Code calls you when it needs you](brand/github-banner.png)

# Pspsps

A small cat in the menu bar or taskbar of your Mac, Windows PC or Linux computer (or a plain circle, if you prefer). It shows what Claude Code is doing in the terminal, VS Code and the Code tab of the Claude app. Connect your computers, and each cat shows the sessions of the others too.

![The cat turns red and goes pspsps when Claude asks something. A click on it leads to the session](brand/demo.gif)

Pspsps is an unofficial tool. It is not made or endorsed by Anthropic.

| Colour | Meaning |
| --- | --- |
| Red, wide eyes | Claude needs you, or ended its answer with a question. With crossed eyes in the list, it stopped because of an error |
| Green, `^_^` | Claude is done. Turns grey when you look at the list |
| Orange, `>_` with a blinking cursor | Claude is working |
| Grey, eyes shut | Nothing is running |

## Install

Download the file for your computer from this project's **Releases** page. You need nothing else.

| Computer | File | Then |
| --- | --- | --- |
| Mac (macOS 13 or later) | `Pspsps-mac.zip` | Open it, drag Pspsps into your Applications folder, open it there and choose **Connect** |
| Windows 10 or 11 | `Pspsps.exe` | Open it and choose **OK** |
| Linux | `pspsps-linux-x86_64.tar.gz`, or `aarch64` for ARM | Unpack it and run `./pspsps install` |

Pspsps backs up Claude Code's settings, adds its status hooks to them and starts at login. Restart Claude Code sessions that are already open.

**The first time you open it, your computer may warn you,** because the app isn't signed with a paid certificate. If you downloaded it from this page and trust it: on a Mac, choose **Done**, then open System Settings > Privacy & Security and choose **Open Anyway**. On Windows, choose **More info > Run anyway**.

**Linux desktops:** the cat is a StatusNotifierItem. KDE, Xfce, Cinnamon and others show it as they are. GNOME needs the [AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/), which Ubuntu already has. Sounds need PipeWire, PulseAudio or ALSA's `aplay`; notifications need `notify-send`.

## Updates

Once a day, Pspsps asks GitHub whether there is a newer version. If there is, the list says **Update to Pspsps ...**: click it and choose **Update**. Your settings, sounds and connected computers stay, and so do your open sessions.

- **Settings > Look for updates every day** turns this off. **Look Now** asks right away.
- **Install updates without asking** is off at first.
- Every version is signed with a key that only the author has and that is not kept on GitHub. Pspsps never installs a file without that signature, and says so.
- On a Mac, macOS may ask you again for a permission that you gave the old version.
- Versions before 3.7 can't update themselves. Install 3.7 or later once by hand.

## If the cat goes missing on a Mac

It is probably behind the MacBook's notch. Open **Pspsps** again (Cmd+Space, type Pspsps, press Return) and it jumps back beside the clock.

## When it alerts you

- When a session needs you, stops because of an error, or is done. It stays quiet if that session's window is in front and you used the computer in the last minute.
- Again after 5 and 15 minutes, if a session still waits for you. Turn this off with **Settings > Remind me**.
- When a working session has been silent for 30 minutes, because Claude may be stuck.
- When another computer can't be reached for two minutes while Claude was working there.

- When a usage limit that stopped a session has reset (see below).

Alerts that come within five seconds of each other are put together: one sound, and one notification for all of them.

**Mute for an Hour** in the menu turns all alerts off for a while. The cat still changes its colour.

**Quiet hours** in the settings do the same every night, between the hours you choose. You can except projects that may always call you. When quiet hours end, you get one call for everything that still waits. If you are still up, choose **Quiet until ...** in the menu to get the calls back for that night.

**Usage limits.** When a limit stops Claude, the list says when it resets. Claude Code normally waits and goes on by itself, and you hear a purr when it does. If it doesn't, you hear the purr two minutes after the reset, and the list says "can continue".

The list says what each session waits for and for how long. If Claude asked a question, you see the question. A session that you named with `/rename` shows that name. With more than ten sessions, those that need you or are done stay in view, and the others fold into lines such as "12 working". If two sessions in one folder would look the same, the list adds how your last message in each one starts.

## Click a session

| The session is | A click |
| --- | --- |
| Open on this computer | Brings its window forward. On a Mac, Apple's Terminal and iTerm also show the right tab: macOS asks once whether Pspsps may do that. An open session is never opened a second time, because two copies would write to the same conversation |
| Closed on this computer | Continues it with `claude --resume` in a terminal, or in the editor it came from. If Claude finished before you closed the session, it stays in the list for an hour after you have seen it |
| On another computer, with Remote Control on | Opens it in the Claude app, or at claude.ai/code in your browser if the app isn't installed |
| On another computer, without Remote Control | Tells you how to turn it on: type `/remote-control` in that session |

## Sounds

Click the cat and choose **Settings**. To add your own, open a list of sounds, choose **Add your own** and put `.wav` files in the folder that opens. Files whose names start with "My " are also copied to a computer that connects to this one.

## Your phone and iPad

Pspsps can call your phone when you have been away from your computers for a minute, with the same sounds. This uses [Pushover](https://pushover.net), an app for iPhone, iPad and Android with a free trial and then a one-time fee.

Choose **Settings > Set up** and follow the steps. **Open Pushover** also opens a folder with the two sounds and an icon to upload there.

- With connected computers, setting it up on one is enough, as long as that one is awake. If you set it up on both, each calls for its own sessions.
- If you see a call on the computer but leave without answering, your phone gets it a minute later. "Done" is only sent within three minutes.
- With Remote Control on, the message has a link to the session.

## Connect your computers

Any two computers can be connected, whatever they run.

1. Install [Tailscale](https://tailscale.com/download) on both and sign in with the same account.
2. On one, click the cat and choose **Settings > Connect > Show a Code**.
3. On the other, choose **Settings > Connect > Enter a Code** and type it.

With three or more computers, connect each pair whose sessions you want to see together.

The list and the settings tell you when a connected computer has an older Pspsps than this one, or a newer one.

## Privacy

- Connected computers send each other: computer name, a random ID, project folder names, session IDs, the name you gave a session, its status and for how long, the name of the tool that is waiting (such as "Bash"), the kind of error, whether a background job is running, when a usage limit resets, the version of Pspsps, and the ID of the session at claude.ai/code while Remote Control is on. When they first connect, the one that enters the code also copies the other's "My ..." sounds. Prompts, code and file contents are never sent.
- On this computer only, Pspsps keeps each session's folder and the first words of your last message (at most 32 characters), to tell sessions apart. Both are deleted with the session.
- When Claude asks you something, Pspsps keeps the question (at most 200 characters) until you answer. It stays on that computer unless you turn on **Show this computer's questions there** for connected computers, or **Include Claude's questions** for your phone. Both are off at first.
- If you set up your phone, session names and texts such as "wants to use Bash" go through Pushover's servers. Turn off **Include names and details** to send only "1 session needs you". Pspsps keeps your two Pushover keys in its settings file on that computer. Your computers never tell them to each other, only whether you are using them and whether they call the phone.
- To look for updates, Pspsps downloads one small file from this project's GitHub page once a day. GitHub then sees your internet address and the version you have, and nothing else.
- The computer that entered the code always makes the call. The one that showed it listens on port 47615, only on its Tailscale address, and only while a computer is connected or a code is shown. Tailscale encrypts the connection.
- A code works once, for ten minutes, and stops after five wrong tries. Each connection gets its own key, which **Disconnect** cancels.

## Limits

- Claude Code reports an answer that ends with a question as finished, so Pspsps reads the end of each answer on that computer to tell the two apart. It can guess wrong, and an offer such as "Want me to add tests?" counts as a question.
- After you approve a step, the cat stays red until that step finishes. Click the session in the list to clear it sooner.
- If Claude ends its turn while a background job runs, the cat turns green and the list says "job still running". This is updated when Claude next takes a turn.
- On Linux, a click can bring a window forward with X11, but not with Wayland. Continuing a closed session works with both.
- Sessions in the Claude app are brought forward with the app, not one by one: it has no link for that yet.
- The reset time of a usage limit comes from the words of Claude Code's own message. If those change, the list says only that a limit stopped Claude, and the purr depends on Claude Code going on by itself.
- If all your computers are asleep, nothing can call your phone.
- Regular Claude chats and cloud sessions are not tracked.

## Uninstall

Click the cat and choose **Settings > Remove**.

## How it is built

| File | What it does |
| --- | --- |
| `src/core.rs` | The rules: what each Claude Code event means, and where sessions are kept |
| `src/link.rs` | Codes, keys and the connection between computers |
| `src/watch.rs` | When to call you, and what the menu says |
| `src/page.rs`, `src/panel.rs`, `src/cat.rs` | The dialogs, the settings and the cat, drawn the same everywhere |
| `src/access.rs` | Tells screen readers what is in the window |
| `src/phone.rs` | Calls the phone through Pushover |
| `src/update.rs` | Looks for a newer version, checks its signature and installs it |
| `src/claude.rs` | Adds the hooks to Claude Code's settings and removes them |
| `src/platform/` | The parts that differ: icon, menu, sounds, notifications, installing |

To build it yourself on a Mac or Linux, install [Rust](https://rustup.rs) 1.92 or later (and on a Mac, Apple's free command line tools), then run `bash install.sh`. To check the result, run `bash check.sh` and watch the cat. `cargo test` checks the rules and draws every window.

### Releasing a version

1. Once: `bash release.sh key` makes the key that signs every version. The secret half goes to `~/.pspsps-release.key`, with a password that you choose. Back up both. Whoever has them can put a program on every computer that runs Pspsps, and without them you can't release an update that anyone's Pspsps accepts. Commit the public half, `assets/update.pub`. A copy without it doesn't look for updates.
2. Once: `bash publish.sh` puts the project on GitHub. It lists every file and asks first. It makes the key too, if there is none yet.
3. For each version: commit your changes, then run `bash release.sh 3.8.0`. GitHub builds the downloads as a draft, your computer tries and signs them, and after one last question they are published.

If you fork Pspsps, change the address in `src/update.rs` and make your own key.

## The look

The cat is drawn on a 16 by 16 grid, and its face is typed. Indigo `#3A30B0`, phosphor `#C9C5FF`, deep `#1D1766`, screen `#F6F5FF`. The logo is set in Pixelify Sans Bold, and the code in the window in IBM Plex Mono, both under the [SIL Open Font License](https://openfontlicense.org). `assets/code.ttf` is IBM Plex Mono cut down to letters and digits, under another name as that licence asks.

## Licence

[MIT](LICENSE). Each release has a `THIRD-PARTY.txt` with the licences of everything that is built in.
