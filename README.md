# Counterfoil

An experimental ledger that doesn't rely on any hard math problem. No problem that can be solved with a potential P = NP proof. A cryptosystem has information-theoretic security (also called unconditional security) if it is secure against adversaries with unlimited computing resources and time. No asymmetric encryption, no key exchange, no block or stream ciphers (like AES or ChaCha), and not even hashing. It relies on one-time pads and Wegman-Carter authentication, together with Shamir's secret sharing and a signature-free Byzantine fault tolerant (BFT) consensus protocol.

I started exploring this because AI is making significant advancements on math problems cryptography relies on. It's not about the fear of raw compute brute force attacks anymore, like quantum computers, but that AI just "solves" math because it's too good at puzzles. Pretty much all existing cryptocurrency and banking infra depends on computational hardness assumptions holding up. So I'm currently trying to explore what a fallback ledger would look like if none of those assumptions can be relied on anymore. Counterfoil survives Pessiland and below.

## Trade-offs

Some centralization and trust assumption increases are unavoidable compared to traditional cryptocurrencies:

- A one-time pad requires the use of a single-use pre-shared key that is larger than or equal to the size of the message being sent. The key must be truly random, and it must never be reused in whole or in part. Every pair of parties has to get that shared random secret key to each other in advance (either physically or through quantum key distribution, whose goal is to enable two parties to produce a shared random secret key known only to them), and every message uses up pad bytes.
- The validator set is fixed and permissioned (`n >= 3f + 1`), unlike a permissionless proof-of-work blockchain like Bitcoin. In practice it is more like a clearing house that stands between member firms to facilitate the exchange of payments.
- Shared-key message authentication codes give deniable authentication, where the participants themselves can be confident in the authenticity of the messages, but it cannot be proved to a third party after the event (since both parties know the MAC key). You still need a subjective court for things like disputes about custodians spending users' funds, because that's impossible to prove in an OTP-based system.

The name comes from a counterfoil. A page in a chequebook consists of both the cheque itself and a stub or counterfoil that is kept as a record, much like a split tally stick where each party retained one half and the two pieces had to match back together as proof.

## Current state

I have an early AI-built prototype. Claude wrote pretty much all of the code and specs so far, I just had the idea. Keep in mind that there is a lot of key functionality still missing, and none of the cryptography has been audited or reviewed by a cryptographer yet.

The main components of this repository are structured as follows:

- `crates/primitives`: Prime field arithmetic over Mersenne primes, one-time pad encryption, and Wegman-Carter message authentication codes based on universal hashing. Shamir's secret sharing divides a secret into parts (the shares) from which the secret can be reassembled only when a sufficient number of shares are combined, decoded here with the Berlekamp-Welch algorithm. There are also entropy health tests and a Toeplitz randomness extractor, which being applied to output from a weak entropy source generates a uniformly random output.
- `crates/pad`: Disk-backed pad store plus implementations of transport protocols (e.g. TCP) for authenticated encryption channels. Like a write-ahead log (where changes are first recorded in the log, which must be written to stable storage, before the changes are written to the database), cursor updates are persisted to stable storage before pad bytes are used, and spent bytes are erased after use.
- `crates/consensus`: Signature-free consensus engine for Byzantine fault tolerant agreement (Simple-IT with pairwise fingerprints). It runs in the simulator as well as over real TCP via `crates/node`, with round pruning and an idle delay so empty rounds don't eat through pads too fast.
- `crates/ledger`: Public ledger with quorum-authorized transfers (`q = 2f + 1`), fees, and MAC-authenticated receipts. Also has built-in bonded escrow where any account can act as the arbitrator, including indefinite bonds that a depositor can't withdraw on their own.
- `crates/node`: Real TCP networking on top of the OTP and Wegman-Carter pad channels, with reliable links that reconnect and resend unacknowledged messages after a drop. This is where the validator and client runtimes live, along with the standalone `counterfoil-validator` binary.
- `crates/demo`: Local four-validator testnet (`cargo run --bin counterfoil-demo`, using `crates/testkit` test randomness so not for real money). It starts four separate `counterfoil-validator` processes over TCP to test a payment, a custodian bond with an arbitrator ruling, another payment finalizing after one validator gets killed, and pad erasure on disk.
- `crates/sim` and `crates/testkit`: Testing libraries for running a simulated network and reproducible test randomness. Neither crate is used in release builds (CI fails if a release crate pulls either one in).
- `spec/`: TLA+ models for the consensus protocol. TLA+ is a formal specification language developed by Leslie Lamport, and since TLA+ specifications are written in a formal language, they are amenable to finite model checking.
- `docs/`: Developer documentation, such as design documents (`consensus.md`, `ledger.md`, `network.md`, `demo.md`) and the decision log (`decisions.md`).

Future work:

- validator state persistence and catch-up after a restart (right now only pads survive a restart)
- public smart contracts
- a private state layer using secure multi-party computation (MPC), which is a subfield of cryptography with the goal of creating methods for parties to jointly compute a function over their inputs while keeping those inputs private

## Running checks

Cargo is distributed by default with Rust, so if you've got `rustc` installed locally you probably also have `cargo` installed locally. With `cargo` already installed, you can run the local four-validator demo with:

```sh
cargo run --bin counterfoil-demo
```

For the tests and other checks, run:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
./ci/check-release-graph.sh
./spec/check.sh
```

`cargo test` runs the tests, and Clippy is a collection of lints to catch common mistakes and improve your Rust code. `./ci/check-release-graph.sh` checks the Cargo dependency graph so test crates or unlisted dependencies don't get into release crates. `./spec/check.sh` runs TLC (needs Java and `tla2tools.jar`); the model checker finds all possible system behaviours up to some number of execution steps, and examines them for violations of desired invariance properties such as safety and liveness.

If you're interested in Counterfoil feel free to test it and make contributions! AI written code and comments etc., are ok, but all human-facing documents should be human-written so that readers have an easier time reading them.
