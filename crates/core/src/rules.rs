//! Per-site rules: `example.com` (and its subdomains), `example.com/path`,
//! or `host:port` for local development servers.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RuleAction {
    /// Never unload.
    Keep,
    /// Unload after this many minutes, instead of the mode's allowance.
    After { minutes: u32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub pattern: String,
    pub action: RuleAction,
}

impl Rule {
    /// Canonical form, or `None` if nothing is left to match on.
    pub fn normalize(pattern: &str) -> Option<String> {
        let p = pattern.trim();
        let p = p.split_once("://").map_or(p, |(_, rest)| rest);
        let p = p.strip_prefix("*.").unwrap_or(p);
        let p = p.trim_end_matches('*').trim_end_matches('/');
        let (host, path) = match p.find('/') {
            Some(i) => (&p[..i], &p[i..]),
            None => (p, ""),
        };
        let host = host.trim_matches('.').to_ascii_lowercase();
        if host.is_empty() || host.contains(char::is_whitespace) {
            return None;
        }
        Some(format!("{host}{path}"))
    }

    /// Length of the match, so the most specific rule wins. Assumes `pattern`
    /// is normalized.
    fn score(&self, url: &Url) -> Option<usize> {
        let (host, path) = match self.pattern.find('/') {
            Some(i) => (&self.pattern[..i], &self.pattern[i..]),
            None => (self.pattern.as_str(), ""),
        };
        let target = if host.contains(':') {
            &url.authority
        } else {
            &url.host
        };
        let host_ok = target == host
            || target
                .strip_suffix(host)
                .is_some_and(|pre| pre.ends_with('.'));
        // Whole path segments only: /mail matches /mail/u/0 but not /mailing.
        let path_ok = path.is_empty()
            || url
                .path
                .strip_prefix(path)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']));
        (host_ok && path_ok).then_some(self.pattern.len())
    }
}

pub fn best<'a>(rules: &'a [Rule], url: &Url) -> Option<&'a RuleAction> {
    rules
        .iter()
        .filter_map(|r| r.score(url).map(|s| (s, &r.action)))
        .max_by_key(|(s, _)| *s)
        .map(|(_, a)| a)
}

/// Just enough URL parsing for policy decisions.
pub struct Url {
    pub scheme: String,
    pub authority: String,
    pub host: String,
    pub path: String,
}

impl Url {
    pub fn parse(s: &str) -> Url {
        let (scheme, rest) = s.split_once(':').unwrap_or(("", s));
        let rest = rest.strip_prefix("//").unwrap_or(rest);
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..end];
        let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let host = match authority.rsplit_once(':') {
            // Not the colons inside a bracketed IPv6 address.
            Some((h, port)) if port.bytes().all(|b| b.is_ascii_digit()) => h,
            _ => authority,
        };
        Url {
            scheme: scheme.to_ascii_lowercase(),
            authority: authority.to_ascii_lowercase(),
            host: host.to_ascii_lowercase(),
            path: rest[end..].to_string(),
        }
    }
    pub fn is_web(&self) -> bool {
        self.scheme == "http" || self.scheme == "https"
    }
    pub fn is_pdf(&self) -> bool {
        let p = self.path.split(['?', '#']).next().unwrap_or("");
        p.to_ascii_lowercase().ends_with(".pdf")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, url: &str) -> bool {
        let r = Rule {
            pattern: Rule::normalize(pattern).unwrap(),
            action: RuleAction::Keep,
        };
        r.score(&Url::parse(url)).is_some()
    }

    #[test]
    fn hosts_match_whole_labels() {
        assert!(matches("example.com", "https://example.com/"));
        assert!(matches("*.example.com", "https://a.b.example.com/x?y"));
        assert!(matches("https://Example.com/", "http://example.com:8080"));
        assert!(!matches("example.com", "https://notexample.com/"));
        assert!(!matches("example.com", "https://example.com.evil.net/"));
        assert!(!matches("example.com", "https://evil.net/?u=example.com"));
        assert!(!matches("example.com", "https://example.com@evil.net/"));
    }

    #[test]
    fn paths_match_whole_segments() {
        assert!(matches("x.com/mail/*", "https://x.com/mail/u/0"));
        assert!(matches("x.com/mail", "https://x.com/mail?a=1"));
        assert!(!matches("x.com/mail", "https://x.com/mailing"));
    }

    #[test]
    fn ports_and_ipv6() {
        assert!(matches("localhost:3000", "http://localhost:3000/app"));
        assert!(!matches("localhost:3000", "http://localhost:4000/app"));
        assert!(matches("localhost", "http://localhost:4000/app"));
        assert_eq!(Url::parse("http://[::1]:80/").host, "[::1]");
        assert_eq!(Url::parse("http://[::1]/").host, "[::1]");
    }

    #[test]
    fn empty_patterns_are_rejected() {
        for p in ["", "  ", "*", "https://", "a b.com", "/x"] {
            assert_eq!(Rule::normalize(p), None, "{p:?}");
        }
    }

    #[test]
    fn most_specific_rule_wins() {
        let rules = vec![
            Rule {
                pattern: "x.com".into(),
                action: RuleAction::Keep,
            },
            Rule {
                pattern: "x.com/feed".into(),
                action: RuleAction::After { minutes: 5 },
            },
        ];
        let got = best(&rules, &Url::parse("https://x.com/feed/1"));
        assert_eq!(got, Some(&RuleAction::After { minutes: 5 }));
    }
}
