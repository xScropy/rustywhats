<div align="center">

<img src="assets/logo.svg" width="128" alt="RustyWhats logo">

# RustyWhats

**WhatsApp on Windows, without the browser inside.**

A native desktop client written in Rust. It opens in a blink, stays tiny in memory, and gets out of your way.

[![License: MIT](https://img.shields.io/badge/license-MIT-D9481C?style=flat-square)](LICENSE)
[![Rust 1.95+](https://img.shields.io/badge/rust-1.95%2B-1D2A3A?style=flat-square&logo=rust)](https://www.rust-lang.org)
[![Windows 10 and 11](https://img.shields.io/badge/windows-10%20%7C%2011-1D2A3A?style=flat-square)](#install)
[![Unofficial](https://img.shields.io/badge/client-unofficial-6B7480?style=flat-square)](#before-you-link-your-phone)

[Install](#install) · [Features](#features) · [How it stays light](#how-it-stays-light) · [Privacy](#privacy) · [Contributing](CONTRIBUTING.md)

<img src="docs/hero.png" alt="RustyWhats in its light and dark looks">

</div>

## Why

A chat app should not need a whole web browser to show you a line of text. RustyWhats draws its own window with Direct2D, keeps your chats in a local SQLite database, and talks to WhatsApp directly. There is no Electron, no WebView and no JavaScript.

| Measured on the built-in demo | |
| --- | --- |
| Start to usable window | **0.2 s** |
| Memory when idle | **27 MB** |
| Switching to another chat | **62 ms** |
| Drawing a frame while scrolling | **10 ms** |

<sub>Median of an optimised build on one Windows 11 PC, demo data, not connected. Run <code>rustywhats --demo --measure --data-dir some-folder</code> to get your own numbers. A large real account, connected and with pictures loaded, takes more: about 80 MB on ours.</sub>

## Features

<table>
<tr>
<td width="50%" valign="top">

### Everyday chat
- Text, photos, videos, files, voice notes and stickers, sound included
- Replies, reactions, edits, forwards, mentions and `@all`
- Polls, quizzes with a right answer, and events to say yes or no to
- Quick replies: write `/` and pick one
- Disappearing and view-once messages
- Several files at once, photos in HD if you like
- Voice notes at 1.5× and 2×, one after the other; pause, listen and trim before sending
- See who reacted, and get a notice when someone does

</td>
<td width="50%" valign="top">

### Find your way
- Instant search in all chats or inside one, by person, type or date
- A calendar that jumps to any day
- Unread, group, favourite and archive filters
- Your own **folders**, which can fill themselves, and coloured labels
- Two chats side by side, or a chat in its own window
- Details, shared media and groups in common beside the chat
- Starred and pinned messages
- Everything shared in a chat, sorted by type

</td>
</tr>
<tr>
<td valign="top">

### The small things
- Mark **part** of a message, then copy or quote just that
- Draw on, write on, crop, turn or **blur part of** a photo before sending
- Trim or shrink a video, or send it as a GIF, a round video or a moving sticker
- Share contacts, a place, or a piece of the screen
- "Remind me" on any message
- Schedule messages for later, once, daily or weekly
- Wrong English words are underlined, with better ones on a right click
- Drafts that stay with their chat
- `Up` edits your last message, `Alt`+arrows change chat

</td>
<td valign="top">

### And the rest
- Statuses: watch, post, reply, and see who reacted or answered
- Groups: make and join them, members, admins, description, picture, rules, requests to join
- Clear or delete chats, disappearing messages for one chat or all new ones
- Communities: make one, add groups, comment on announcements
- Downloads and uploads with speed and time left, saved where you like
- Several accounts, one open at a time
- Light and dark looks in WhatsApp green, blue or orange, in the size you like (`Ctrl` with `+` or `-`)
- Arabic and other right-to-left text, mixed with English, done properly
- Your own colour, font, chat background and text size; a compact mode
- Voice and video calls, alone or in a group, with call links and screen sharing (**experimental**)

</td>
</tr>
</table>

<div align="center">
<img src="docs/quote-part.png" width="49%" alt="Copy or quote just the words you mean: marked words and the right-click menu">
<img src="docs/find-a-day.png" width="49%" alt="Search inside a chat, or jump to any day with the calendar">
<img src="docs/folders.png" width="49%" alt="Folders, labels and drafts that stay with their chat">
<img src="docs/groups.png" width="49%" alt="Manage a group: members, admins, name and invite link">
<img src="docs/quiz-event.png" width="49%" alt="A quiz with its right answer, and an event with who is coming">
<img src="docs/side-by-side.png" width="49%" alt="Two chats side by side">
</div>

## Before you link your phone

RustyWhats is an **unofficial** client. Please read this first:

- WhatsApp does not support or allow third-party clients, and **an account that uses one can be limited or banned**. It has not happened to us so far, but nobody can promise it will not happen to you. Do not try it with a number you cannot afford to lose.
- It is young. The parts that need no connection have over 300 automated tests, but not every feature has been tried on many real accounts. Calls above all are experimental.
- It links as an extra device, like WhatsApp Web does. You can remove it at any time on your phone, under **Linked devices**.

## Install

### Download

Get the latest `RustyWhats-…-setup.exe` from [Releases](../../releases) and run it. It installs for you alone and needs no administrator; Windows lists it under **Installed apps**, where you can remove it again. The program is not code-signed, so Windows may show a SmartScreen warning the first time.

### Build it yourself

You need [Rust](https://rustup.rs) 1.95 or newer and the Visual Studio Build Tools with the C++ workload.

```powershell
git clone https://github.com/xScropy/rustywhats
cd rustywhats
cargo run --release
```

The first build compiles everything and can take ten minutes or more. After that it is quick.

Then scan the code with your phone: **WhatsApp → Linked devices → Link a device**.

Only want a look around? This opens made-up chats and connects to nothing:

```powershell
cargo run --release -- --demo
```

The setup file is made from a release build:

```powershell
cargo build --release
target\release\rustywhats-setup.exe --pack RustyWhats-setup.exe target\release\rustywhats.exe LICENSE
```

## How it stays light

- **It draws itself.** Direct2D and DirectWrite, straight into a picture in memory. No GPU driver is loaded for a window of flat colour and text, which alone saves some 50 MB.
- **It lays out only what you see.** A chat with a hundred thousand messages costs the same as one with a hundred.
- **The window never waits.** Disk, network, pictures and sound each have their own thread. What you send goes into a saved queue first, so it survives a lost connection or a restart.
- **It leans on Windows** for video, the camera, the microphone and echo cancellation.

```
src/
├── ui/      the window: drawing, text layout, every page
├── store/   SQLite: chats, search, receipts, the outgoing queue
├── net/     the WhatsApp connection
├── audio/   voice notes and call sound
└── text/    writing direction, links, mentions, formatting
```

The connection stands on the excellent [`whatsapp-rust`](https://crates.io/crates/whatsapp-rust).

## Privacy

- There is no RustyWhats server, no account, no analytics and no telemetry. It talks to WhatsApp and your own computer.
- One exception, and only for links **you** type: to make a preview, the page behind the link is asked for once.
- Your chats lie in `%LOCALAPPDATA%\RustyWhats`, readable by your Windows user. They are **not encrypted by RustyWhats**, so protect your computer account.
- The log holds counts and events. It never holds messages, names or numbers.

## Questions

<details>
<summary><b>Is there a version for macOS or Linux?</b></summary>
<br>
No. Being small comes from using Windows directly. The <code>store</code>, <code>net</code> and <code>text</code> parts are mostly portable, the window is not.
</details>

<details>
<summary><b>Do I need to keep my phone online?</b></summary>
<br>
No, as with any linked device. Some old files are fetched through the phone, and those need it.
</details>

<details>
<summary><b>What is missing?</b></summary>
<br>
Group calls, screen sharing, channels and communities.
</details>

## Contributing

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) shows how to work on the window without linking a phone. If RustyWhats made your computer a little quieter, a ⭐ helps others find it.

## License

[MIT](LICENSE). The bundled Noto Color Emoji font is under the [SIL Open Font License](assets/NotoColorEmoji-LICENSE.txt).

<sub>RustyWhats is an independent project. It is not affiliated with, endorsed by or sponsored by WhatsApp LLC or Meta Platforms, Inc. "WhatsApp" is a trademark of its owner and is used here only to say what this program works with.</sub>
