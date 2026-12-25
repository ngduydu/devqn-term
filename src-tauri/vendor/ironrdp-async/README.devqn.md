This is ironrdp-async 0.14.0 from crates.io with one change in `src/framed.rs`: data of other channels (sound, clipboard,
graphics) that arrives while the session is activated is kept and read again afterwards. Without it the server waits
forever for an answer, and the screen stays black.
Remove this folder and its `[patch.crates-io]` entry once a release contains a fix.
