//! The validator's configuration file: plain text, one `key = value` per
//! line, `#` starts a comment. No secrets go in it; key material is in the
//! deployment directory it points to.
//!
//! ```text
//! # Which validator this is, and how many faulty ones the committee tolerates.
//! id = 0
//! tolerated_faults = 1
//! # The deployment directory holding this validator's pads.
//! root = /var/lib/counterfoil
//! # Every validator's address, in id order. This one listens on its own.
//! validator = 127.0.0.1:7000
//! validator = 127.0.0.1:7001
//! validator = 127.0.0.1:7002
//! validator = 127.0.0.1:7003
//! # Every validator's fee account, in id order.
//! fee_account = 900
//! fee_account = 901
//! fee_account = 902
//! fee_account = 903
//! # Client accounts: id and opening balance. The validator shares pads
//! # with each of them.
//! account = 100 1000
//! account = 101 500
//! min_fee = 1
//! round_timeout_ms = 2000
//! idle_delay_ms = 200
//! ```
//!
//! `validator`, `fee_account` and `account` repeat; every other key appears
//! exactly once. Unknown keys are errors, so a typo cannot silently fall
//! back to a default.

use crate::validator::ValidatorConfig;
use itl_ledger::{AccountId, Amount, Params};
use std::collections::BTreeSet;
use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "configuration: {}", self.0)
    }
}

impl std::error::Error for ConfigError {}

fn number<T: std::str::FromStr>(line: usize, key: &str, value: &str) -> Result<T, ConfigError> {
    value.parse().map_err(|_| ConfigError(format!("line {line}: `{value}` is not a valid value for `{key}`")))
}

pub fn parse_validator_config(text: &str) -> Result<ValidatorConfig, ConfigError> {
    let (mut id, mut f, mut root, mut min_fee, mut round_timeout, mut idle_delay) = (None, None, None, None, None, None);
    let (mut validators, mut fee_accounts, mut balances) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen = BTreeSet::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let content = raw.split('#').next().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        let (key, value) = content
            .split_once('=')
            .map(|(k, v)| (k.trim(), v.trim()))
            .ok_or_else(|| ConfigError(format!("line {line}: expected `key = value`")))?;
        let repeats = matches!(key, "validator" | "fee_account" | "account");
        if !repeats && !seen.insert(key.to_string()) {
            return Err(ConfigError(format!("line {line}: `{key}` is set twice")));
        }
        match key {
            "id" => id = Some(number::<u32>(line, key, value)?),
            "tolerated_faults" => f = Some(number::<usize>(line, key, value)?),
            "root" => root = Some(PathBuf::from(value)),
            "validator" => validators.push(number::<SocketAddr>(line, key, value)?),
            "fee_account" => fee_accounts.push(number::<AccountId>(line, key, value)?),
            "account" => {
                let (account, balance) = value
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| ConfigError(format!("line {line}: `account` takes an id and a balance")))?;
                balances.push((number::<AccountId>(line, key, account)?, number::<Amount>(line, key, balance.trim())?));
            }
            "min_fee" => min_fee = Some(number::<Amount>(line, key, value)?),
            "round_timeout_ms" => round_timeout = Some(number::<u64>(line, key, value)?),
            "idle_delay_ms" => idle_delay = Some(number::<u64>(line, key, value)?),
            _ => return Err(ConfigError(format!("line {line}: unknown key `{key}`"))),
        }
    }
    let missing = |key: &str| ConfigError(format!("`{key}` is missing"));
    let id = id.ok_or_else(|| missing("id"))?;
    let f = f.ok_or_else(|| missing("tolerated_faults"))?;
    if validators.len() < 3 * f + 1 {
        return Err(ConfigError(format!("{} validators cannot tolerate {f} faulty ones; 3f + 1 are needed", validators.len())));
    }
    if id as usize >= validators.len() {
        return Err(ConfigError(format!("id {id} is not among the {} validators listed", validators.len())));
    }
    if fee_accounts.len() != validators.len() {
        return Err(ConfigError("there must be one `fee_account` per `validator`".into()));
    }
    let mut params = Params::new(fee_accounts, f);
    params.min_fee = min_fee.ok_or_else(|| missing("min_fee"))?;
    Ok(ValidatorConfig {
        id,
        f,
        root: root.ok_or_else(|| missing("root"))?,
        validators,
        clients: balances.iter().map(|(account, _)| *account).collect(),
        params,
        balances,
        round_timeout_ms: round_timeout.ok_or_else(|| missing("round_timeout_ms"))?,
        idle_delay_ms: idle_delay.ok_or_else(|| missing("idle_delay_ms"))?,
        observer: None,
    })
}

/// The configuration file for `cfg`. Parsing it gives `cfg` back.
pub fn render_validator_config(cfg: &ValidatorConfig) -> String {
    let mut out = String::from("# Counterfoil validator configuration. No secrets here; key material is under `root`.\n");
    out += &format!("id = {}\ntolerated_faults = {}\nroot = {}\n", cfg.id, cfg.f, cfg.root.display());
    for addr in &cfg.validators {
        out += &format!("validator = {addr}\n");
    }
    for account in &cfg.params.validators {
        out += &format!("fee_account = {account}\n");
    }
    for (account, balance) in &cfg.balances {
        out += &format!("account = {account} {balance}\n");
    }
    out += &format!(
        "min_fee = {}\nround_timeout_ms = {}\nidle_delay_ms = {}\n",
        cfg.params.min_fee, cfg.round_timeout_ms, cfg.idle_delay_ms
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "
        # a comment
        id = 2
        tolerated_faults = 1
        root = /var/lib/counterfoil   # trailing comment
        validator = 127.0.0.1:7000
        validator = 127.0.0.1:7001
        validator = 127.0.0.1:7002
        validator = 127.0.0.1:7003
        fee_account = 900
        fee_account = 901
        fee_account = 902
        fee_account = 903
        account = 100 1000
        account = 101   500
        min_fee = 3
        round_timeout_ms = 2000
        idle_delay_ms = 200
    ";

    #[test]
    fn a_configuration_parses_and_renders_back() {
        let cfg = parse_validator_config(GOOD).unwrap();
        assert_eq!((cfg.id, cfg.f, cfg.validators.len()), (2, 1, 4));
        assert_eq!(cfg.root, PathBuf::from("/var/lib/counterfoil"));
        assert_eq!(cfg.params.validators, vec![900, 901, 902, 903]);
        assert_eq!((cfg.params.quorum, cfg.params.min_fee), (3, 3));
        assert_eq!(cfg.balances, vec![(100, 1000), (101, 500)]);
        assert_eq!(cfg.clients, vec![100, 101]);
        assert_eq!((cfg.round_timeout_ms, cfg.idle_delay_ms), (2000, 200));

        let again = parse_validator_config(&render_validator_config(&cfg)).unwrap();
        assert_eq!(render_validator_config(&again), render_validator_config(&cfg));
        assert_eq!(again.validators, cfg.validators);
    }

    #[test]
    fn mistakes_are_reported_with_their_line() {
        let broken = |from: &str, to: &str| parse_validator_config(&GOOD.replace(from, to)).err().map(|e| e.0).unwrap_or_default();
        assert!(broken("id = 2", "id = two").contains("line 3"));
        assert!(broken("min_fee = 3", "min_fee = 3\n min_fee = 4").contains("set twice"));
        assert!(broken("idle_delay_ms = 200", "idle_delay = 200").contains("unknown key `idle_delay`"));
        assert!(broken("root = /var/lib/counterfoil", "").contains("`root` is missing"));
        assert!(broken("account = 100 1000", "account = 100").contains("an id and a balance"));
        assert!(broken("validator = 127.0.0.1:7003", "").contains("3f + 1"));
        assert!(broken("fee_account = 903", "").contains("one `fee_account` per `validator`"));
        assert!(broken("id = 2", "id = 9").contains("not among"));
        assert!(broken("id = 2", "id 2").contains("expected `key = value`"));
        assert!(broken("validator = 127.0.0.1:7000", "validator = localhost").contains("not a valid value"));
    }
}
