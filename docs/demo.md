# The localhost demo and the validator binary

Engineering notes for `crates/demo` and for the `counterfoil-validator`
binary in `crates/node`.

## Running the demo

    cargo run --bin counterfoil-demo

From the repository root. It takes a few seconds and needs nothing but a
Rust toolchain. Options, after `--`:

| Option | Effect |
|---|---|
| `--dir <path>` | Put pads and configuration in `<path>` (which must be empty or absent) and keep them |
| `--keep-dir` | Keep the temporary directory instead of removing it |
| `--validator <binary>` | Use this `counterfoil-validator` instead of building one. The environment variable `COUNTERFOIL_VALIDATOR` does the same |

What it does:

1. Provisions pads for four validators (`n = 4`, `f = 1`, authorization
   quorum 3, finality at 2 matching notices) and four accounts: `alice`,
   `bob`, `custodian`, `court`.
2. Asks the system for four free localhost ports and writes each validator's
   configuration file.
3. Starts four `counterfoil-validator` processes. They talk over TCP with
   pads read from disk, exactly as in `docs/network.md`. The four clients run
   inside the demo process, each with a link to every validator.
4. Walks through a payment, a bond that its depositor fails to withdraw and
   an arbitrator then splits, and a payment made after one validator has
   been killed. Every result it prints is one it has checked: a client-side
   result is final only after `f + 1` validators sent the same notice, and
   balances are read from every running validator and must agree.
5. Stops the remaining validators, then checks on disk that every pad byte
   any party consumed is zero and that the next unused mask is intact, and
   that balances plus fees equal the genesis supply on every ledger.

It exits with status 0 only if every check passed.

**The demo is not a deployment.** Its pads come from a seeded test
generator, on the same machine that uses them. That is the one thing a real
deployment must never do. The crate depends on `itl-testkit` for this and is
therefore not a release crate: `ci/check-release-graph.sh` does not list it,
and nothing it links can end up in a validator.

The demo starts validators with their standard input and output attached
to it. Each validator stops when its input closes, so if the demo dies for
any reason, including being killed, the validators go with it. A drop
guard also kills any that are still running when the demo returns.

To find the validator binary, the demo runs `cargo build -p itl-node --bin
counterfoil-validator` for its own profile and target directory, which does
nothing when the binary is current, and then uses the binary next to
itself.

## The validator binary

    counterfoil-validator --config <file> [--exit-on-stdin-eof]

One validator as one process. It opens the pads and fingerprint keys that
already exist under its deployment directory. It contains no random number
generator and creates no key material.

It stops on SIGINT or SIGTERM and, with `--exit-on-stdin-eof`, when its
standard input closes. Stopping means: end the consensus and ledger thread,
close every link, make pad erasures durable, print the last lines, exit
with status 0. The signal handler is the binary's only `unsafe` code: two
calls to the C library's `signal`, with a handler that sets an atomic flag.

### Configuration file

Plain text, one `key = value` per line, `#` starts a comment. Parsed by
`itl_node::config`, with no external crate.

    id = 0
    tolerated_faults = 1
    root = /var/lib/counterfoil
    validator = 127.0.0.1:7000
    validator = 127.0.0.1:7001
    validator = 127.0.0.1:7002
    validator = 127.0.0.1:7003
    fee_account = 900
    fee_account = 901
    fee_account = 902
    fee_account = 903
    account = 100 1000
    account = 101 500
    min_fee = 1
    round_timeout_ms = 2000
    idle_delay_ms = 200

| Key | Meaning |
|---|---|
| `id` | Which validator this is; it listens on its own `validator` address |
| `tolerated_faults` | `f`. There must be at least `3f + 1` validators |
| `root` | The deployment directory (layout in `docs/network.md`) |
| `validator` | One per validator, in id order: where it listens |
| `fee_account` | One per validator, in id order: where its fees go |
| `account` | A client account and its opening balance. The validator shares pads with it |
| `min_fee` | Smallest fee an operation may carry |
| `round_timeout_ms` | Consensus round timer. Must exceed the idle delay plus seven message delays |
| `idle_delay_ms` | How long a leader with nothing to propose waits. Sets what an idle committee spends in pad |

`validator`, `fee_account` and `account` repeat; every other key appears
exactly once. An unknown key, a repeated key, a missing key or a malformed
value is an error naming the line. The file holds no secrets.

Every validator of a committee must be given the same validators, fee
accounts, accounts and `min_fee`: together they are the genesis.

### Output

On standard output, none of it secret:

- `ready id=… listen=… pid=…` once listening.
- `status round=… height=… peers=… total=… genesis=… escrowed=… pad_peers=masks:enc pad_clients=masks:enc balances=account:balance,…`
  about ten times a second.
- `final id=… links=party:masks:enc,…` when it stops: the pad each link
  consumed by sending, final because nothing is sent any more.

The demo reads these to show balances and pad consumption. They are a
convenience for an operator on the same machine, not an authenticated
channel; what a client relies on is the `f + 1` matching notices it
receives over its own pad channels.

## Testing

`crates/demo/tests/demo.rs` runs the real demo binary, which starts the
four real validator processes, and requires exit status 0, the expected
lines of the walkthrough and summary, and that no validator process is left
running. It then starts one validator alone from the pads the demo left and
checks that it exits with status 0 and a `final` line when its input
closes, on SIGTERM and on SIGINT.

## Limits

- A validator that is killed and started again reconnects but does not
  catch up (`docs/network.md`). The demo kills one and does not restart it.
- The ports are chosen by binding and releasing them, so another program
  could take one in between. The demo would then fail to start, not
  misbehave.
- Everything runs on one machine, with messages delivered in well under a
  millisecond. Latencies printed by the demo say nothing about a wide-area
  deployment.
