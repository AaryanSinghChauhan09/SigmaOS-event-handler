#![forbid(unsafe_code)]
//! SigmaOS-event-handler — udev rule engine.
//!
//! Parses udev rules files, compiles match keys (SUBSYSTEM, KERNEL,
//! ATTR{...}, ENV{...}, modalias) and assignments (NAME, SYMLINK,
//! RUN, MODE, GROUP, TAG), and evaluates rules against device events.

use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Eq,     // ==
    Ne,     // !=
    Add,    // +=
    Assign, // =
    Remove, // -=
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub file: String,
    pub line_no: usize,
    pub matches: Vec<(String, Op, String)>,
    pub assigns: Vec<(String, Op, String)>,
}

/// Parse udev rules text (comments, line continuations).
pub fn parse_rules(text: &str, file: &str) -> Vec<Rule> {
    // handle \ continuations
    let mut rules = Vec::new();
    let mut line_no = 0usize;
    let mut pending = String::new();
    for raw in text.lines() {
        line_no += 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.ends_with('\\') {
            pending.push_str(line.trim_end_matches('\\').trim());
            pending.push(' ');
            continue;
        }
        pending.push_str(line);
        let full = std::mem::take(&mut pending);
        if let Some(rule) = parse_rule_line(&full, file, line_no) {
            rules.push(rule);
        }
    }
    rules
}

/// Parse a single rule line into matches + assigns.
fn parse_rule_line(line: &str, file: &str, line_no: usize) -> Option<Rule> {
    let mut matches = Vec::new();
    let mut assigns = Vec::new();
    // tokenize respecting quotes
    let tokens = tokenize(line);
    for tok in tokens {
        // match ops: ==, != ; assign ops: =, +=, -=
        for (op_str, op) in [
            ("==", Op::Eq),
            ("!=", Op::Ne),
            ("+=", Op::Add),
            ("-=", Op::Remove),
            ("=", Op::Assign),
        ] {
            if let Some((k, v)) = tok.split_once(op_str) {
                // ATTR{/foo/bar}="val" form: key may be ATTR{x}
                let key = k.trim().to_string();
                let val = v.trim_matches('"').to_string();
                if key.is_empty() {
                    continue;
                }
                match op {
                    Op::Eq | Op::Ne => matches.push((key, op, val)),
                    _ => assigns.push((key, op, val)),
                }
                break;
            }
        }
    }
    if matches.is_empty() && assigns.is_empty() {
        return None;
    }
    Some(Rule {
        file: file.to_string(),
        line_no,
        matches,
        assigns,
    })
}

/// Tokenize a rule line, respecting double quotes.
fn tokenize(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for c in line.chars() {
        match c {
            '"' => {
                in_quote = !in_quote;
            }
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    // udev separates assignments with commas — strip trailing comma from each token
    out.into_iter()
        .map(|t| t.trim_end_matches(',').to_string())
        .collect()
}

/// Device event context: key→value environment for matching.
pub type DeviceEnv = BTreeMap<String, String>;

/// Does a rule match a device env?
pub fn rule_matches(rule: &Rule, env: &DeviceEnv) -> bool {
    for (key, op, val) in &rule.matches {
        let actual = env.get(key);
        let m = match op {
            Op::Eq => actual.map(|a| pattern_match(val, a)).unwrap_or(false),
            Op::Ne => !actual.map(|a| pattern_match(val, a)).unwrap_or(false),
            _ => false, // match ops only use == and !=
        };
        if !m {
            return false;
        }
    }
    true
}

/// udev-style pattern match: * and ? wildcards.
pub fn pattern_match(pattern: &str, value: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    // simple glob: * matches any seq, ? matches one char
    fn rec(p: &[u8], v: &[u8]) -> bool {
        if p.is_empty() {
            return v.is_empty();
        }
        match p[0] {
            b'*' => (0..=v.len()).any(|i| rec(&p[1..], &v[i..])),
            b'?' => !v.is_empty() && rec(&p[1..], &v[1..]),
            c => !v.is_empty() && v[0] == c && rec(&p[1..], &v[1..]),
        }
    }
    rec(pattern.as_bytes(), value.as_bytes())
}

/// Load all rules from a dir (sorted by filename).
pub fn load_dir(dir: &Path) -> Vec<Rule> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut files: Vec<_> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".rules"))
        .collect();
    files.sort_by_key(|e| e.file_name());
    for f in files {
        if let Ok(t) = std::fs::read_to_string(f.path()) {
            out.extend(parse_rules(&t, &f.path().to_string_lossy()));
        }
    }
    out
}

/// Apply matching rules to a device env → resulting assignments.
pub fn evaluate(rules: &[Rule], env: &DeviceEnv) -> Vec<(String, String)> {
    let mut result: BTreeMap<String, String> = BTreeMap::new();
    for rule in rules {
        if !rule_matches(rule, env) {
            continue;
        }
        for (k, op, v) in &rule.assigns {
            match op {
                Op::Assign => {
                    result.insert(k.clone(), v.clone());
                }
                Op::Add => {
                    let cur = result.entry(k.clone()).or_default();
                    if !cur.is_empty() {
                        cur.push(' ');
                    }
                    cur.push_str(v);
                }
                Op::Remove => {
                    result.remove(k);
                }
                _ => {}
            }
        }
    }
    result.into_iter().collect()
}

/// Find rules matching a device (for debugging).
pub fn trace(rules: &[Rule], env: &DeviceEnv) -> Vec<usize> {
    rules
        .iter()
        .enumerate()
        .filter(|(_, r)| rule_matches(r, env))
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_basic_rule() {
        let t = "SUBSYSTEM==\"block\", KERNEL==\"sd*\", NAME=\"disk/%k\"\n# comment\nACTION==\"add\", RUN+=\"/bin/echo hi\"\n";
        let rules = parse_rules(t, "test.rules");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].matches.len(), 2);
        assert_eq!(rules[0].assigns.len(), 1);
        assert_eq!(rules[1].assigns[0].1, Op::Add);
    }

    #[test]
    fn continuation_lines() {
        let t = "SUBSYSTEM==\"net\", \\\n KERNEL==\"eth*\", \\\n NAME=\"net/%k\"\n";
        let rules = parse_rules(t, "t");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].matches.len(), 2);
    }

    #[test]
    fn glob_match() {
        assert!(pattern_match("sd*", "sda"));
        assert!(pattern_match("sd?", "sda"));
        assert!(!pattern_match("sd?", "sdab"));
        assert!(pattern_match("*", "anything"));
    }

    #[test]
    fn rule_evaluation() {
        let t = "SUBSYSTEM==\"input\", KERNEL==\"event*\", MODE=\"0660\", GROUP=\"input\"\n";
        let rules = parse_rules(t, "t");
        let mut env = DeviceEnv::new();
        env.insert("SUBSYSTEM".into(), "input".into());
        env.insert("KERNEL".into(), "event3".into());
        let out = evaluate(&rules, &env);
        assert!(out.iter().any(|(k, v)| k == "MODE" && v == "0660"));
        assert!(out.iter().any(|(k, v)| k == "GROUP" && v == "input"));
    }

    #[test]
    fn non_matching() {
        let t = "SUBSYSTEM==\"block\", NAME=\"x\"\n";
        let rules = parse_rules(t, "t");
        let mut env = DeviceEnv::new();
        env.insert("SUBSYSTEM".into(), "net".into());
        assert!(evaluate(&rules, &env).is_empty());
    }
}
