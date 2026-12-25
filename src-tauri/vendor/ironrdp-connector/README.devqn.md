This is ironrdp-connector 0.14.0 from crates.io with two changes:

- `src/connection_finalization.rs`, `src/connection_activation.rs`: pointers, graphics and keyboard indicators that a
  server may send while the session is activated are skipped. The original ends the connection with "unexpected server
  message", most often after the window was resized.
- `Sequence::defers` tells the driver (see `../ironrdp-async`) to keep data of other channels until the activation is
  complete.

Remove this folder and its `[patch.crates-io]` entry once a release contains a fix.
