//! KiCad-style glob matching shared by `.kicad_pro` netclass patterns and
//! CLI/MCP net selection filters (`include_nets` / `exclude_nets`).
//!
//! Supports `*` (any sequence), `?` (one character), and `[...]` character
//! classes with ranges (`[0-9]`, `[a-z]`) and negation (`[!...]` / `[^...]`).

/// Match `text` against `pattern` (case-sensitive glob).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    fn rec(
        pi: usize,
        ti: usize,
        p: &[char],
        t: &[char],
        memo: &mut std::collections::HashMap<(usize, usize), bool>,
    ) -> bool {
        if let Some(v) = memo.get(&(pi, ti)) {
            return *v;
        }
        let result = if pi == p.len() {
            ti == t.len()
        } else {
            match p[pi] {
                '*' => {
                    let mut any = false;
                    for k in ti..=t.len() {
                        if rec(pi + 1, k, p, t, memo) {
                            any = true;
                            break;
                        }
                    }
                    any
                }
                '?' => ti < t.len() && rec(pi + 1, ti + 1, p, t, memo),
                '[' => {
                    if let Some(close) = p[pi + 1..].iter().position(|c| *c == ']') {
                        let end = pi + 1 + close;
                        if ti >= t.len() {
                            false
                        } else {
                            let c = t[ti];
                            let mut neg = false;
                            let mut k = pi + 1;
                            if k < end && (p[k] == '!' || p[k] == '^') {
                                neg = true;
                                k += 1;
                            }
                            let mut hit = false;
                            while k < end {
                                if k + 2 < end && p[k + 1] == '-' {
                                    if c >= p[k] && c <= p[k + 2] {
                                        hit = true;
                                    }
                                    k += 3;
                                } else {
                                    if c == p[k] {
                                        hit = true;
                                    }
                                    k += 1;
                                }
                            }
                            (hit != neg) && rec(end + 1, ti + 1, p, t, memo)
                        }
                    } else {
                        ti < t.len() && t[ti] == '[' && rec(pi + 1, ti + 1, p, t, memo)
                    }
                }
                c => ti < t.len() && t[ti] == c && rec(pi + 1, ti + 1, p, t, memo),
            }
        };
        memo.insert((pi, ti), result);
        result
    }
    rec(0, 0, &p, &t, &mut std::collections::HashMap::new())
}

/// True when `text` matches any of the patterns (empty filter = no match).
pub fn glob_match_any(patterns: &[String], text: &str) -> bool {
    patterns.iter().any(|p| glob_match(p, text))
}
