This is ironrdp-connector 0.14.0 from crates.io with one change, in `src/connection_finalization.rs` and
`src/connection_activation.rs`: messages that a server may send while the session is activated (pointers, graphics,
keyboard indicators, channel data) are skipped. The original ends the connection with "unexpected server message", most
often after the window was resized.
Remove this folder and its `[patch.crates-io]` entry once a release contains a fix.
