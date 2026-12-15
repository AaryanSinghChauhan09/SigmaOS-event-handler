#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-udev — udev rules CLI.
//!
//! Usage:
//!   sigmaos-udev count [dir]         # rule count
//!   sigmaos-udev rules [dir]         # list rules
//!   sigmaos-udev match <key=val>...  # evaluate rules against env
//!   sigmaos-udev files [dir]         # rules files

use event_handler as lib;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("count");
    let dir = args
        .get(2)
        .map(Path::new)
        .unwrap_or(Path::new("/etc/udev/rules.d"));
    let rules = lib::load_dir(dir);
    match cmd {
        "count" => {
            println!("{} rule(s) in {}", rules.len(), dir.display());
            ExitCode::SUCCESS
        }
        "rules" => {
            for (i, r) in rules.iter().enumerate() {
                let m: Vec<String> = r
                    .matches
                    .iter()
                    .map(|(k, o, v)| format!("{k}{o:?}{v}"))
                    .collect();
                let a: Vec<String> = r
                    .assigns
                    .iter()
                    .map(|(k, o, v)| format!("{k}{o:?}{v}"))
                    .collect();
                println!("{:<4} {}:{}", i, r.file, r.line_no);
                if !m.is_empty() {
                    println!("      match: {}", m.join(", "));
                }
                if !a.is_empty() {
                    println!("      set:   {}", a.join(", "));
                }
            }
            ExitCode::SUCCESS
        }
        "files" => {
            let Ok(rd) = std::fs::read_dir(dir) else {
                eprintln!("{}: unreadable", dir.display());
                return ExitCode::FAILURE;
            };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.ends_with(".rules") {
                    println!("{n}");
                }
            }
            ExitCode::SUCCESS
        }
        "match" => {
            let mut env = BTreeMap::new();
            for kv in &args[2..] {
                if let Some((k, v)) = kv.split_once('=') {
                    env.insert(k.to_string(), v.to_string());
                }
            }
            let hits = lib::trace(&rules, &env);
            let applied = lib::evaluate(&rules, &env);
            println!("{} rule(s) matched", hits.len());
            for (k, v) in &applied {
                println!("  {k}={v}");
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: sigmaos-udev <count|rules|files|match> [dir]");
            ExitCode::from(2)
        }
    }
}
