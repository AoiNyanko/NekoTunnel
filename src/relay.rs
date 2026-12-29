//! A relay's rendezvous address is its identity. Transport overrides are
//! strictly local: never forward a custom URL, and never accept one from a peer.
use crate::{identity::Config, server_config::endpoint};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use url::Url;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct Options {
    // Missing mode on a populated old profile preserves its pinned address
    // and its shared WSS gateway, even if the address looks auto-derived.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relay_mode: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relay_protocol: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relay_rules: Vec<Rule>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    relay: String,
    protocol: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    url: String,
}

fn node(raw: &str) -> Result<String> {
    ensure!(
        raw.len() <= 300 && raw.trim() == raw,
        "invalid relay address"
    );
    Ok(endpoint(raw, 21117)?.to_ascii_lowercase())
}

fn websocket(protocol: &str, value: &str) -> Result<Url> {
    ensure!(
        value.len() <= 512
            && value.starts_with(&format!("{protocol}://"))
            && !value.contains(['@', '\\', '#', '?'])
            && !value.chars().any(|c| c.is_whitespace() || c.is_control())
            && !value[(protocol.len() + 3)..].starts_with('/'),
        "invalid relay URL"
    );
    let mut url = Url::parse(value).context("invalid relay URL")?;
    ensure!(
        url.host().is_some() && url.port() != Some(0),
        "invalid relay URL"
    );
    if url.path() == "/" {
        url.set_path("/ws/relay");
    }
    Ok(url)
}

impl Options {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.relay_mode.as_str(), "" | "auto" | "fixed"),
            "invalid relay mode"
        );
        ensure!(
            matches!(
                self.relay_protocol.as_str(),
                "" | "auto" | "tcp" | "ws" | "wss"
            ),
            "invalid relay protocol"
        );
        ensure!(self.relay_rules.len() <= 64, "too many relay rules");
        let mut seen = HashSet::new();
        for rule in &self.relay_rules {
            let target = node(&rule.relay)?;
            ensure!(seen.insert(target.clone()), "duplicate relay rule");
            ensure!(
                matches!(rule.protocol.as_str(), "tcp" | "ws" | "wss"),
                "invalid relay rule"
            );
            if !rule.url.is_empty() {
                ensure!(rule.protocol != "tcp", "TCP relay cannot use a URL");
                websocket(&rule.protocol, &rule.url)?;
            } else if rule.protocol == "ws" {
                ws_address(&target)?;
            }
        }
        Ok(())
    }

    fn lookup(&self, target: &str) -> Option<&Rule> {
        self.relay_rules
            .iter()
            .find(|r| node(&r.relay).is_ok_and(|s| s == target))
    }
}

fn ws_address(target: &str) -> Result<String> {
    let (host, port) = target.rsplit_once(':').context("missing relay port")?;
    let ws = port
        .parse::<u16>()?
        .checked_add(2)
        .context("WS port overflow")?;
    Ok(format!("ws://{host}:{ws}/ws/relay"))
}

pub(crate) struct Plan {
    pub node: String,
    pub url: Option<Url>,
    pub path: &'static str,
    pub remote_hint: bool,
}

pub(crate) fn selected(c: &Config, offered: &str) -> Result<String> {
    if c.relay_options.relay_mode == "auto" && !offered.is_empty() {
        node(offered)
    } else {
        node(&c.relay)
    }
}

pub(crate) fn plan(c: &Config, offered: &str) -> Result<Plan> {
    let target = selected(c, offered)?;
    let opts = &c.relay_options;
    let rule = opts.lookup(&target);
    let mode = rule.map_or(opts.relay_protocol.as_str(), |r| r.protocol.as_str());
    let inherit = mode.is_empty() || mode == "auto";
    let use_shared = inherit
        && c.protocol == "wss"
        && (opts.relay_mode.is_empty() || (opts.relay_mode == "auto" && target == node(&c.relay)?));
    let remote_hint = target != node(&c.relay)? && rule.is_none();
    let (path, url) = if use_shared {
        ("wss", Some(websocket("wss", &c.wss)?))
    } else if mode == "wss" || (inherit && c.protocol == "wss") || mode == "ws" {
        let protocol = if mode == "ws" { "ws" } else { "wss" };
        let address = match rule.filter(|r| !r.url.is_empty()) {
            Some(r) => r.url.clone(),
            None if protocol == "ws" => ws_address(&target)?,
            None => {
                let (host, _) = target.rsplit_once(':').context("missing relay port")?;
                format!("wss://{host}/ws/relay")
            }
        };
        (protocol, Some(websocket(protocol, &address)?))
    } else {
        ("hbbr", None)
    };
    Ok(Plan {
        node: target,
        url,
        path,
        remote_hint,
    })
}

// HBBS forwards RequestRelay from the controller. Only honor addresses
// previously offered to this Host by HBBS or explicitly configured locally.
#[derive(Default)]
pub(crate) struct Offers(std::collections::VecDeque<(String, std::time::Instant)>);
impl Offers {
    pub fn note(&mut self, offered: &str) {
        let Ok(target) = node(offered) else {
            return;
        };
        self.0.retain(|(s, _)| s != &target);
        if self.0.len() == 64 {
            self.0.pop_front();
        }
        self.0.push_back((target, std::time::Instant::now()));
    }
    pub fn allows(&self, c: &Config, offered: &str) -> bool {
        let Ok(target) = plan(c, offered) else {
            return false;
        };
        !target.remote_hint
            || self
                .0
                .iter()
                .any(|(s, t)| s == &target.node && t.elapsed().as_secs() < 90)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn profile_defaults_preserve_legacy_and_inherit_only_active_signalling() -> Result<()> {
        let (mut c, mut other, _) = crate::identity::tests::fixture();
        let mut base = json!({"host":"id.example","key":c.key,"relay":"relay.example",
            "wss":"wss://gateway.example:9443","api":"https://api.example","protocol":"auto"});
        c.import_server(&base.to_string())?;
        let old = plan(&c, "new.example")?;
        assert_eq!(
            (old.node.as_str(), old.path),
            ("relay.example:21117", "hbbr")
        );
        c.protocol = "wss".into();
        assert_eq!(
            plan(&c, "new.example")?.url.unwrap().as_str(),
            "wss://gateway.example:9443/ws/relay"
        );
        base["relay_mode"] = json!("auto");
        base["protocol"] = json!("wss");
        c.import_server(&base.to_string())?;
        assert_eq!(
            plan(&c, "")?.url.unwrap().as_str(),
            "wss://gateway.example:9443/ws/relay"
        );
        assert_eq!(
            plan(&c, "New.example:44117")?.url.unwrap().as_str(),
            "wss://new.example/ws/relay"
        );
        base["relay_rules"] = json!([
            {"relay":"TCP.example","protocol":"tcp"},
            {"relay":"ws.example:23333","protocol":"ws"},
            {"relay":"custom.example","protocol":"wss","url":"wss://gateway.example:8443/custom"},
            {"relay":"[2001:db8::1]","protocol":"wss"}
        ]);
        c.import_server(&base.to_string())?;
        other.import_server(&c.export_server()?)?;
        assert!(c.relay_options == other.relay_options);
        assert_eq!(plan(&other, "tcp.example:21117")?.path, "hbbr");
        assert_eq!(
            plan(&other, "ws.example:23333")?.url.unwrap().as_str(),
            "ws://ws.example:23335/ws/relay"
        );
        assert_eq!(
            plan(&other, "custom.example")?.url.unwrap().as_str(),
            "wss://gateway.example:8443/custom"
        );
        assert_eq!(
            plan(&other, "2001:db8::1")?.url.unwrap().as_str(),
            "wss://[2001:db8::1]/ws/relay"
        );
        other.protocol = "auto".into();
        assert_eq!(plan(&other, "unseen.example")?.path, "hbbr");
        assert_eq!(plan(&other, "ws.example:23333")?.path, "ws");
        other.relay_options.relay_mode = "fixed".into();
        assert_eq!(plan(&other, "unseen.example")?.node, "id.example:21117");
        let mut serialized = serde_json::to_value(&other)?;
        let saved: Config = serde_json::from_value(serialized.clone())?;
        assert!(other.same_registration(&saved));
        serialized["unknown"] = json!(1);
        assert!(serde_json::from_value::<Config>(serialized).is_err());
        Ok(())
    }
    #[test]
    fn rules_and_forwarded_addresses_are_not_arbitrary_urls() -> Result<()> {
        let (mut c, _, _) = crate::identity::tests::fixture();
        let mut profile = json!({"host":"id.example","key":c.key});
        c.import_server(&profile.to_string())?;
        assert_eq!(plan(&c, "new.example")?.node, "new.example:21117");
        let mut offers = Offers::default();
        assert!(!offers.allows(&c, "other.example"));
        offers.note("other.example:21117");
        assert!(offers.allows(&c, "Other.Example"));
        for invalid in [
            "wss://example/ws/relay",
            "example/path",
            "user@example",
            "[bad]",
            "example:0",
        ] {
            assert!(plan(&c, invalid).is_err());
        }
        for rules in [
            json!([{"relay":"a","protocol":"tcp"},{"relay":"A:21117","protocol":"ws"}]),
            json!([{"relay":"a:65535","protocol":"ws"}]),
            json!([{"relay":"a","protocol":"ws","url":"wss://a"}]),
            json!([{"relay":"a","protocol":"wss","url":"wss://a/key?secret"}]),
            json!([{"relay":"a","protocol":"wss","url":"wss://user@host"}]),
            json!([{"relay":"a","protocol":"tcp","url":"ws://a"}]),
        ] {
            profile["relay_rules"] = rules;
            assert!(c.import_server(&profile.to_string()).is_err());
        }
        Ok(())
    }
}
