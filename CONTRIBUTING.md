# Contributing

Thank you for helping! A few things make it easier.

## Work without a phone

Most of RustyWhats can be built and seen without any connection:

```powershell
# The interface alone, with made-up chats. Builds much faster.
cargo run --no-default-features --example showcase -- light
cargo run --no-default-features --example chat_check -- dark
```

## Before a pull request

```powershell
cargo clippy --all-targets -- -D warnings
cargo clippy --no-default-features --all-targets -- -D warnings
cargo test
```

- One change per pull request, with a test where that is possible.
- The window must never wait for the disk or the network.
- Changes to the database go into a new `src/store/schema_N.sql`. Never change one that was released.

## Reporting a bug

Say what you did, what you expected and what happened, with your Windows version. `rustywhats.log` in the data folder holds only counts and events, so it is safe to attach. **Never attach `chats.db` or `session.db`: they hold your messages and your link to WhatsApp.**

Found a security problem? Please report it privately through the repository's **Security** tab instead of an issue.
