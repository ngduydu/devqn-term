This is ironrdp-pdu 0.12.0 from crates.io with one change, in `src/crypto/rsa.rs`: the length check of the server's
licensing key counts whole bytes. The original refuses valid 512-bit keys whose first bits are zero ("RSA public key
modulus is shorter than 512 bits"), so sign-in to servers with such a key always failed.
Remove this folder and the `[patch.crates-io]` entry once a release contains a fix.
