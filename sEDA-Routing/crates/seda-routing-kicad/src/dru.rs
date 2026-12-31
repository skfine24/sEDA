//! KiCad custom DRC rule (`.kicad_dru`) loader.
//!
//! Supports the electrical per-net subset relevant to routing:
//! constraints `clearance`, `track_width`, `via_diameter`, `via_drill` /
//! `hole_size`, with conditions built from `A.NetClass`, `A.NetName`/`A.Net`,
//! `A.Type`, `A.Layer`/`B.Layer` comparisons combined with `&&`, `||`, `!` and
//! parentheses. Layer-dependent conditions resolve to the copper layers where
//! they hold; rules that match only part of a net's routing layers are later
//! skipped by the rule compiler with a note rather than applied to every layer.
//! `intersectsArea`, `fromTo`, `fromTree`, unknown fields and unknown
//! constraint kinds are skipped and reported in a concise warning.

use std::collections::BTreeMap;
use std::path::Path;

use seda_routing_core::{glob_match, Board, CustomDruRule};

use crate::sexpr::SExpr;

pub fn load_dru_rules(
    pcb_path: &Path,
    board: &Board,
    warnings: &mut Vec<String>,
) -> Vec<CustomDruRule> {
    let path = pcb_path.with_extension("kicad_dru");
    if !path.is_file() {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        warnings.push(format!(
            "kicad_dru could not be read ({}): custom rules ignored",
            path.display()
        ));
        return Vec::new();
    };
    let text = text.trim_start_matches('\u{feff}');
    let cleaned = strip_hash_comments(text);
    let forms = match SExpr::parse_many(&cleaned) {
        Ok(f) => f,
        Err(e) => {
            warnings.push(format!(
                "kicad_dru parse failed ({}): custom rules ignored ({e})",
                path.display()
            ));
            return Vec::new();
        }
    };
    let mut rules: Vec<CustomDruRule> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    // Auto-detected diff-pair membership (`<base>_P` / `<base>_N`) for
    // `A.inDiffPair(pattern)` conditions; explicit requirements pairs are
    // resolved later in rule compilation.
    let mut pair_map: std::collections::HashMap<String, String> = Default::default();
    for net in &board.nets {
        if let Some(base) = net.name.strip_suffix("_P") {
            if board.nets.iter().any(|n| n.name == format!("{base}_N")) {
                pair_map.insert(net.name.clone(), base.to_string());
                pair_map.insert(format!("{base}_N"), base.to_string());
            }
        }
    }
    let mut copper_stack: Vec<usize> = board
        .copper_layers
        .iter()
        .map(|l| l.stack_index)
        .collect();
    copper_stack.sort_unstable();
    let layer_name_of = |idx: usize| -> &str {
        board
            .copper_layers
            .iter()
            .find(|l| l.stack_index == idx)
            .map(|l| l.name.as_str())
            .unwrap_or("")
    };
    let any_layer = copper_stack
        .first()
        .map(|i| layer_name_of(*i))
        .unwrap_or("");
    let nc_of = |net_name: &str| -> &str {
        board
            .netclasses
            .iter()
            .find(|class| class.nets.iter().any(|n| n == net_name))
            .map(|class| class.name.as_str())
            .or_else(|| {
                board
                    .netclasses
                    .iter()
                    .find(|class| class.name == "Default")
                    .map(|class| class.name.as_str())
            })
            .unwrap_or("Default")
    };
    for form in &forms {
        if form.head() != Some("rule") {
            continue;
        }
        let name = form
            .atom_at(1)
            .map(|s| s.to_string())
            .unwrap_or_else(|| "rule".into());
        // Resolve `(layer outer|inner|"F.Cu")` to copper stack indices.
        let mut layer_filter: Vec<usize> = Vec::new();
        if let Some(layer_expr) = form.get("layer") {
            let spec = layer_expr.atom_at(1).unwrap_or("");
            let mut stack: Vec<usize> = board
                .copper_layers
                .iter()
                .map(|l| l.stack_index)
                .collect();
            stack.sort_unstable();
            let resolved: Vec<usize> = match spec.to_ascii_lowercase().as_str() {
                "outer" => {
                    let mut v = Vec::new();
                    if let Some(f) = stack.first() {
                        v.push(*f);
                    }
                    if let Some(l) = stack.last() {
                        if !v.contains(l) {
                            v.push(*l);
                        }
                    }
                    v
                }
                "inner" => {
                    if stack.len() > 2 {
                        stack[1..stack.len() - 1].to_vec()
                    } else {
                        Vec::new()
                    }
                }
                _ => board.layer_index(spec).map(|i| vec![i]).unwrap_or_default(),
            };
            if resolved.is_empty() {
                skipped.push(format!("{name}: unknown or empty layer '{spec}'"));
                continue;
            }
            layer_filter = resolved;
        }
        let Some(condition) = form.get("condition").and_then(|c| c.atom_at(1)) else {
            skipped.push(format!("{name}: missing condition"));
            continue;
        };
        let expr = match parse_condition(condition) {
            Ok(e) => e,
            Err(reason) => {
                skipped.push(format!("{name}: condition unsupported ({reason})"));
                continue;
            }
        };
        let pair_expr = uses_b(&expr);
        let layer_dep = uses_layer(&expr);
        let mut supported_any = false;
        for c in form.get_all("constraint") {
            let kind = c.atom_at(1).unwrap_or("");
            let (norm_kind, type_ctx) = match kind {
                "clearance" => ("clearance", None),
                "track_width" => ("track_width", Some("Track")),
                "via_diameter" => ("via_diameter", Some("Via")),
                "via_drill" | "hole_size" => ("via_drill", Some("Via")),
                "diff_pair_gap" => ("diff_pair_gap", Some("Track")),
                "diff_pair_uncoupled" => ("diff_pair_uncoupled", Some("Track")),
                "length" => ("length", Some("Track")),
                "skew" => ("skew", Some("Track")),
                _ => continue,
            };
            let min = parse_length(c.get("min"));
            let max = parse_length(c.get("max"));
            let opt = parse_length(c.get("opt"));
            if min.is_none() && max.is_none() && opt.is_none() {
                continue;
            }
            if pair_expr {
                if norm_kind != "clearance" {
                    skipped.push(format!(
                        "{name}: B.* condition only supported for clearance"
                    ));
                    continue;
                }
                let Some(req) = min.or(opt).or(max) else {
                    continue;
                };
                let candidate_layers: Vec<usize> = if layer_dep {
                    if layer_filter.is_empty() {
                        copper_stack.clone()
                    } else {
                        layer_filter.clone()
                    }
                } else {
                    Vec::new()
                };
                let mut pairs: Vec<(String, String)> = Vec::new();
                let mut pairs_by_layers: BTreeMap<Vec<usize>, Vec<(String, String)>> =
                    BTreeMap::new();
                for i in 0..board.nets.len() {
                    for j in (i + 1)..board.nets.len() {
                        let n1 = &board.nets[i].name;
                        let n2 = &board.nets[j].name;
                        let nc1 = nc_of(n1);
                        let nc2 = nc_of(n2);
                        let pair1 = pair_map.get(n1).map(|s| s.as_str());
                        let pair2 = pair_map.get(n2).map(|s| s.as_str());
                        if layer_dep {
                            let mut matched_layers: Vec<usize> = Vec::new();
                            for &li in &candidate_layers {
                                let lname = layer_name_of(li);
                                let mut matched_layer = false;
                                for (t1, t2) in [
                                    ("Track", "Track"),
                                    ("Track", "Via"),
                                    ("Via", "Track"),
                                    ("Via", "Via"),
                                ] {
                                    let a1 = NetCtx {
                                        net: n1,
                                        netclass: nc1,
                                        typ: t1,
                                        pair: pair1,
                                        layer: lname,
                                    };
                                    let b1 = NetCtx {
                                        net: n2,
                                        netclass: nc2,
                                        typ: t2,
                                        pair: pair2,
                                        layer: lname,
                                    };
                                    let a2 = NetCtx {
                                        net: n2,
                                        netclass: nc2,
                                        typ: t1,
                                        pair: pair2,
                                        layer: lname,
                                    };
                                    let b2 = NetCtx {
                                        net: n1,
                                        netclass: nc1,
                                        typ: t2,
                                        pair: pair1,
                                        layer: lname,
                                    };
                                    if eval_expr(&expr, &a1, &b1)
                                        || eval_expr(&expr, &a2, &b2)
                                    {
                                        matched_layer = true;
                                        break;
                                    }
                                }
                                if matched_layer {
                                    matched_layers.push(li);
                                }
                            }
                            if !matched_layers.is_empty() {
                                pairs_by_layers
                                    .entry(matched_layers)
                                    .or_default()
                                    .push((n1.clone(), n2.clone()));
                            }
                        } else {
                            let mut matched = false;
                            for (t1, t2) in [
                                ("Track", "Track"),
                                ("Track", "Via"),
                                ("Via", "Track"),
                                ("Via", "Via"),
                            ] {
                                let a1 = NetCtx {
                                    net: n1,
                                    netclass: nc1,
                                    typ: t1,
                                    pair: pair1,
                                    layer: any_layer,
                                };
                                let b1 = NetCtx {
                                    net: n2,
                                    netclass: nc2,
                                    typ: t2,
                                    pair: pair2,
                                    layer: any_layer,
                                };
                                let a2 = NetCtx {
                                    net: n2,
                                    netclass: nc2,
                                    typ: t1,
                                    pair: pair2,
                                    layer: any_layer,
                                };
                                let b2 = NetCtx {
                                    net: n1,
                                    netclass: nc1,
                                    typ: t2,
                                    pair: pair1,
                                    layer: any_layer,
                                };
                                if eval_expr(&expr, &a1, &b1) || eval_expr(&expr, &a2, &b2) {
                                    matched = true;
                                    break;
                                }
                            }
                            if matched {
                                pairs.push((n1.clone(), n2.clone()));
                            }
                        }
                    }
                }
                if layer_dep {
                    if pairs_by_layers.is_empty() {
                        continue;
                    }
                    supported_any = true;
                    for (ls, ps) in pairs_by_layers {
                        let rule_layers =
                            if layer_filter.is_empty() && ls.len() == copper_stack.len() {
                                Vec::new()
                            } else {
                                ls
                            };
                        rules.push(CustomDruRule {
                            name: name.clone(),
                            constraint: "clearance".into(),
                            min_mm: Some(req),
                            max_mm: max,
                            opt_mm: opt,
                            nets: Vec::new(),
                            pairs: ps,
                            layers: rule_layers,
                            raw_condition: condition.to_string(),
                        });
                    }
                } else {
                    if pairs.is_empty() {
                        continue;
                    }
                    supported_any = true;
                    rules.push(CustomDruRule {
                        name: name.clone(),
                        constraint: "clearance".into(),
                        min_mm: Some(req),
                        max_mm: max,
                        opt_mm: opt,
                        nets: Vec::new(),
                        pairs,
                        layers: layer_filter.clone(),
                        raw_condition: condition.to_string(),
                    });
                }
                continue;
            }
            let mut nets: Vec<String> = Vec::new();
            let mut nets_by_layers: BTreeMap<Vec<usize>, Vec<String>> = BTreeMap::new();
            for net in &board.nets {
                let nc = nc_of(&net.name);
                let pair = pair_map.get(&net.name).map(|s| s.as_str());
                if layer_dep {
                    let candidate_layers: Vec<usize> = if layer_filter.is_empty() {
                        copper_stack.clone()
                    } else {
                        layer_filter.clone()
                    };
                    let mut matched_layers: Vec<usize> = Vec::new();
                    for &li in &candidate_layers {
                        let lname = layer_name_of(li);
                        let matched = match type_ctx {
                            Some(t) => {
                                let ctx = NetCtx {
                                    net: &net.name,
                                    netclass: nc,
                                    typ: t,
                                    pair,
                                    layer: lname,
                                };
                                eval_expr(&expr, &ctx, &ctx)
                            }
                            None => ["Track", "Via", "Pad"].iter().any(|t| {
                                let ctx = NetCtx {
                                    net: &net.name,
                                    netclass: nc,
                                    typ: t,
                                    pair,
                                    layer: lname,
                                };
                                eval_expr(&expr, &ctx, &ctx)
                            }),
                        };
                        if matched {
                            matched_layers.push(li);
                        }
                    }
                    if !matched_layers.is_empty() {
                        nets_by_layers
                            .entry(matched_layers)
                            .or_default()
                            .push(net.name.clone());
                    }
                } else {
                    let matched = match type_ctx {
                        Some(t) => {
                            let ctx = NetCtx {
                                net: &net.name,
                                netclass: nc,
                                typ: t,
                                pair,
                                layer: any_layer,
                            };
                            eval_expr(&expr, &ctx, &ctx)
                        }
                        None => ["Track", "Via", "Pad"].iter().any(|t| {
                            let ctx = NetCtx {
                                net: &net.name,
                                netclass: nc,
                                typ: t,
                                pair,
                                layer: any_layer,
                            };
                            eval_expr(&expr, &ctx, &ctx)
                        }),
                    };
                    if matched {
                        nets.push(net.name.clone());
                    }
                }
            }
            if layer_dep {
                if nets_by_layers.is_empty() {
                    continue;
                }
                supported_any = true;
                for (ls, ns) in nets_by_layers {
                    let rule_layers =
                        if layer_filter.is_empty() && ls.len() == copper_stack.len() {
                            Vec::new()
                        } else {
                            ls
                        };
                    rules.push(CustomDruRule {
                        name: name.clone(),
                        constraint: norm_kind.to_string(),
                        min_mm: min,
                        max_mm: max,
                        opt_mm: opt,
                        nets: ns,
                        pairs: Vec::new(),
                        layers: rule_layers,
                        raw_condition: condition.to_string(),
                    });
                }
                continue;
            }
            if nets.is_empty() {
                continue;
            }
            supported_any = true;
            rules.push(CustomDruRule {
                name: name.clone(),
                constraint: norm_kind.to_string(),
                min_mm: min,
                max_mm: max,
                opt_mm: opt,
                nets,
                pairs: Vec::new(),
                layers: layer_filter.clone(),
                raw_condition: condition.to_string(),
            });
        }
        if !supported_any {
            skipped.push(format!("{name}: no supported electrical constraint"));
        }
    }
    if !skipped.is_empty() {
        let shown: Vec<String> = skipped.iter().take(3).cloned().collect();
        warnings.push(format!(
            "kicad_dru: {} rule(s) skipped (unsupported subset: {}{})",
            skipped.len(),
            shown.join("; "),
            if skipped.len() > shown.len() { "; ..." } else { "" }
        ));
    }
    rules
}

/// Remove `# ...` line comments outside quoted strings.
fn strip_hash_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut in_comment = false;
    for ch in text.chars() {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
                out.push(ch);
            }
            continue;
        }
        if let Some(q) = quote {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '#' => in_comment = true,
            '\'' | '"' => {
                quote = Some(ch);
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn parse_length(expr: Option<&SExpr>) -> Option<f64> {
    let raw = expr?.atom_at(1)?;
    parse_length_value(raw)
}

fn parse_length_value(raw: &str) -> Option<f64> {
    let s = raw.trim();
    let bytes = s.as_bytes();
    let mut end = 0usize;
    while end < bytes.len()
        && (bytes[end].is_ascii_digit()
            || matches!(bytes[end], b'.' | b'+' | b'-' | b'e' | b'E'))
    {
        end += 1;
    }
    if end == 0 {
        return None;
    }
    let num: f64 = s[..end].parse().ok()?;
    let unit = s[end..].trim().to_ascii_lowercase();
    let scale = match unit.as_str() {
        "" | "mm" => 1.0,
        "um" => 0.001,
        "mil" => 0.0254,
        "in" => 25.4,
        "cm" => 10.0,
        "m" => 1000.0,
        _ => return None,
    };
    let v = num * scale;
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    NetClass,
    NetName,
    Type,
    Layer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    A,
    B,
}

#[derive(Debug, Clone)]
struct NetCtx<'a> {
    net: &'a str,
    netclass: &'a str,
    typ: &'a str,
    /// Base name of the differential pair this net belongs to, if known.
    pair: Option<&'a str>,
    /// Copper layer name currently evaluated (`A.Layer` / `B.Layer`).
    layer: &'a str,
}

#[derive(Debug, Clone)]
enum DruExpr {
    And(Box<DruExpr>, Box<DruExpr>),
    Or(Box<DruExpr>, Box<DruExpr>),
    Not(Box<DruExpr>),
    Cmp {
        side: Side,
        field: Field,
        value: String,
        negate: bool,
    },
    CmpFields {
        left_side: Side,
        left_field: Field,
        right_side: Side,
        right_field: Field,
        negate: bool,
    },
    InDiffPair {
        side: Side,
        pattern: String,
    },
}

fn uses_b(expr: &DruExpr) -> bool {
    match expr {
        DruExpr::And(a, b) | DruExpr::Or(a, b) => uses_b(a) || uses_b(b),
        DruExpr::Not(a) => uses_b(a),
        DruExpr::Cmp { side, .. } | DruExpr::InDiffPair { side, .. } => *side == Side::B,
        DruExpr::CmpFields {
            left_side,
            right_side,
            ..
        } => *left_side == Side::B || *right_side == Side::B,
    }
}

fn uses_layer(expr: &DruExpr) -> bool {
    match expr {
        DruExpr::And(a, b) | DruExpr::Or(a, b) => uses_layer(a) || uses_layer(b),
        DruExpr::Not(a) => uses_layer(a),
        DruExpr::Cmp { field, .. } => *field == Field::Layer,
        DruExpr::CmpFields {
            left_field,
            right_field,
            ..
        } => *left_field == Field::Layer || *right_field == Field::Layer,
        DruExpr::InDiffPair { .. } => false,
    }
}

fn field_value<'a>(field: Field, ctx: &'a NetCtx<'a>) -> &'a str {
    match field {
        Field::NetClass => ctx.netclass,
        Field::NetName => ctx.net,
        Field::Type => ctx.typ,
        Field::Layer => ctx.layer,
    }
}

fn eval_expr(expr: &DruExpr, a: &NetCtx<'_>, b: &NetCtx<'_>) -> bool {
    match expr {
        DruExpr::And(x, y) => eval_expr(x, a, b) && eval_expr(y, a, b),
        DruExpr::Or(x, y) => eval_expr(x, a, b) || eval_expr(y, a, b),
        DruExpr::Not(x) => !eval_expr(x, a, b),
        DruExpr::Cmp {
            side,
            field,
            value,
            negate,
        } => {
            let ctx = match side {
                Side::A => a,
                Side::B => b,
            };
            let actual = field_value(*field, ctx);
            let matched = if value.contains(['*', '?', '[']) {
                glob_match(&value.to_ascii_lowercase(), &actual.to_ascii_lowercase())
            } else {
                value.eq_ignore_ascii_case(actual)
            };
            matched != *negate
        }
        DruExpr::CmpFields {
            left_side,
            left_field,
            right_side,
            right_field,
            negate,
        } => {
            let lctx = match left_side {
                Side::A => a,
                Side::B => b,
            };
            let rctx = match right_side {
                Side::A => a,
                Side::B => b,
            };
            let lv = field_value(*left_field, lctx);
            let rv = field_value(*right_field, rctx);
            lv.eq_ignore_ascii_case(rv) != *negate
        }
        DruExpr::InDiffPair { side, pattern } => {
            let ctx = match side {
                Side::A => a,
                Side::B => b,
            };
            ctx.pair
                .map(|pair| {
                    if pattern == "*" {
                        true
                    } else {
                        glob_match(&pattern.to_ascii_lowercase(), &pair.to_ascii_lowercase())
                            || glob_match(
                                &pattern.to_ascii_lowercase(),
                                &ctx.net.to_ascii_lowercase(),
                            )
                    }
                })
                .unwrap_or(false)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Eq,
    Ne,
    And,
    Or,
    Not,
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            '&' => {
                if chars.get(i + 1) == Some(&'&') {
                    out.push(Tok::And);
                    i += 2;
                } else {
                    return Err("single '&'".into());
                }
            }
            '|' => {
                if chars.get(i + 1) == Some(&'|') {
                    out.push(Tok::Or);
                    i += 2;
                } else {
                    return Err("single '|'".into());
                }
            }
            '=' => {
                if chars.get(i + 1) == Some(&'=') {
                    out.push(Tok::Eq);
                    i += 2;
                } else {
                    return Err("single '='".into());
                }
            }
            '!' => {
                if chars.get(i + 1) == Some(&'=') {
                    out.push(Tok::Ne);
                    i += 2;
                } else {
                    out.push(Tok::Not);
                    i += 1;
                }
            }
            '\'' | '"' => {
                let quote = c;
                i += 1;
                let mut val = String::new();
                let mut closed = false;
                while i < chars.len() {
                    let ch = chars[i];
                    if ch == '\\' && i + 1 < chars.len() {
                        val.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    if ch == quote {
                        closed = true;
                        i += 1;
                        break;
                    }
                    val.push(ch);
                    i += 1;
                }
                if !closed {
                    return Err("unterminated string".into());
                }
                out.push(Tok::Str(val));
            }
            c if c.is_alphanumeric() || matches!(c, '_' | '.' | '$') => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '.' | '$'))
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let lower = word.to_ascii_lowercase();
                match lower.as_str() {
                    "and" => out.push(Tok::And),
                    "or" => out.push(Tok::Or),
                    "not" => out.push(Tok::Not),
                    _ => out.push(Tok::Ident(word)),
                }
            }
            other => return Err(format!("unexpected character '{other}'")),
        }
    }
    Ok(out)
}

struct CondParser<'a> {
    toks: &'a [Tok],
    pos: usize,
}

impl CondParser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }
    fn parse_or(&mut self) -> Result<DruExpr, String> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(Tok::Or)) {
            self.next();
            let right = self.parse_and()?;
            left = DruExpr::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_and(&mut self) -> Result<DruExpr, String> {
        let mut left = self.parse_unary()?;
        while matches!(self.peek(), Some(Tok::And)) {
            self.next();
            let right = self.parse_unary()?;
            left = DruExpr::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_unary(&mut self) -> Result<DruExpr, String> {
        match self.peek() {
            Some(Tok::Not) => {
                self.next();
                Ok(DruExpr::Not(Box::new(self.parse_unary()?)))
            }
            Some(Tok::LParen) => {
                self.next();
                let inner = self.parse_or()?;
                match self.next() {
                    Some(Tok::RParen) => Ok(inner),
                    _ => Err("missing ')'".into()),
                }
            }
            _ => self.parse_cmp(),
        }
    }
    fn parse_cmp(&mut self) -> Result<DruExpr, String> {
        let field_raw = match self.next() {
            Some(Tok::Ident(s)) => s,
            _ => return Err("expected property".into()),
        };
        let lower = field_raw.to_ascii_lowercase();
        let (side, prop) = if let Some(rest) = lower.strip_prefix("a.") {
            (Side::A, rest)
        } else if let Some(rest) = lower.strip_prefix("b.") {
            (Side::B, rest)
        } else {
            return Err(format!("unsupported property {field_raw}"));
        };
        // Function-style predicate: `A.inDiffPair('pattern')`.
        if prop == "indiffpair" {
            match (self.next(), self.next(), self.next()) {
                (Some(Tok::LParen), Some(Tok::Str(pattern)), Some(Tok::RParen)) => {
                    return Ok(DruExpr::InDiffPair { side, pattern });
                }
                _ => return Err("expected inDiffPair('pattern')".into()),
            }
        }
        let negate = match self.next() {
            Some(Tok::Eq) => false,
            Some(Tok::Ne) => true,
            _ => return Err("expected '==' or '!='".into()),
        };
        // Property-to-property comparison, e.g. `A.Layer == B.Layer`.
        if let Some(Tok::Ident(rhs_raw)) = self.peek().cloned() {
            let lower_rhs = rhs_raw.to_ascii_lowercase();
            if lower_rhs.starts_with("a.") || lower_rhs.starts_with("b.") {
                self.next();
                let (right_side, right_prop) = if let Some(rest) = lower_rhs.strip_prefix("a.") {
                    (Side::A, rest)
                } else {
                    (Side::B, lower_rhs.strip_prefix("b.").unwrap_or(""))
                };
                let left_field = parse_field_prop(prop, &field_raw)?;
                let right_field = parse_field_prop(right_prop, &rhs_raw)?;
                return Ok(DruExpr::CmpFields {
                    left_side: side,
                    left_field,
                    right_side,
                    right_field,
                    negate,
                });
            }
        }
        let field = parse_field_prop(prop, &field_raw)?;
        let value = match self.next() {
            Some(Tok::Str(s)) => s,
            _ => return Err("expected quoted value".into()),
        };
        Ok(DruExpr::Cmp {
            side,
            field,
            value,
            negate,
        })
    }
}

fn parse_field_prop(prop: &str, raw: &str) -> Result<Field, String> {
    match prop {
        "netclass" => Ok(Field::NetClass),
        "netname" | "net" => Ok(Field::NetName),
        "type" => Ok(Field::Type),
        "layer" => Ok(Field::Layer),
        _ => Err(format!("unsupported property {raw}")),
    }
}

fn parse_condition(condition: &str) -> Result<DruExpr, String> {
    let toks = tokenize(condition)?;
    if toks.is_empty() {
        return Err("empty condition".into());
    }
    let mut parser = CondParser { toks: &toks, pos: 0 };
    let expr = parser.parse_or()?;
    if parser.pos != toks.len() {
        return Err("trailing tokens".into());
    }
    Ok(expr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(net: &'a str, nc: &'a str, typ: &'a str) -> NetCtx<'a> {
        NetCtx {
            net,
            netclass: nc,
            typ,
            pair: None,
            layer: "F.Cu",
        }
    }
    fn ctx_layer<'a>(net: &'a str, nc: &'a str, typ: &'a str, layer: &'a str) -> NetCtx<'a> {
        NetCtx {
            net,
            netclass: nc,
            typ,
            pair: None,
            layer,
        }
    }
    fn ctx_pair<'a>(net: &'a str, pair: &'a str) -> NetCtx<'a> {
        NetCtx {
            net,
            netclass: "Default",
            typ: "Track",
            pair: Some(pair),
            layer: "F.Cu",
        }
    }

    #[test]
    fn parses_supported_condition_forms() {
        let e = parse_condition("(A.NetClass == '85Ohm-diff*')").unwrap();
        assert!(eval_expr(
            &e,
            &ctx("USB_DP", "85Ohm-diff-90", "Track"),
            &ctx("GND", "Default", "Track")
        ));
        assert!(!eval_expr(
            &e,
            &ctx("USB_DP", "Default", "Track"),
            &ctx("GND", "Default", "Track")
        ));

        let e = parse_condition("A.NetName == '+5V' || A.NetClass == 'Power'").unwrap();
        assert!(eval_expr(&e, &ctx("+5V", "Default", "Track"), &ctx("GND", "Default", "Track")));
        assert!(eval_expr(&e, &ctx("VCC", "Power", "Track"), &ctx("GND", "Default", "Track")));
        assert!(!eval_expr(&e, &ctx("GND", "Default", "Track"), &ctx("GND", "Default", "Track")));

        let e = parse_condition("A.Type == 'Track' && A.NetClass != 'HV'").unwrap();
        assert!(eval_expr(&e, &ctx("SIG", "Default", "Track"), &ctx("GND", "Default", "Track")));
        assert!(!eval_expr(&e, &ctx("SIG", "HV", "Track"), &ctx("GND", "Default", "Track")));
        assert!(!eval_expr(&e, &ctx("SIG", "Default", "Via"), &ctx("GND", "Default", "Track")));

        let e = parse_condition("A.NetClass == 'HV' && B.NetClass != 'HV'").unwrap();
        assert!(uses_b(&e));
        assert!(eval_expr(&e, &ctx("HV1", "HV", "Track"), &ctx("SIG", "Default", "Track")));
        assert!(!eval_expr(&e, &ctx("HV1", "HV", "Track"), &ctx("HV2", "HV", "Track")));

        let e = parse_condition("A.inDiffPair('*')").unwrap();
        assert!(eval_expr(&e, &ctx_pair("CLK_P", "CLK"), &ctx("GND", "Default", "Track")));
        assert!(!eval_expr(&e, &ctx("CLK_P", "Default", "Track"), &ctx("GND", "Default", "Track")));
        let e = parse_condition("A.inDiffPair('USB*')").unwrap();
        assert!(eval_expr(&e, &ctx_pair("USB_DP", "USB"), &ctx("GND", "Default", "Track")));
        assert!(!eval_expr(&e, &ctx_pair("CLK_P", "CLK"), &ctx("GND", "Default", "Track")));

        let e = parse_condition("A.Layer == 'F.Cu'").unwrap();
        assert!(uses_layer(&e));
        assert!(eval_expr(&e, &ctx("SIG", "Default", "Track"), &ctx("GND", "Default", "Track")));
        assert!(!eval_expr(
            &e,
            &ctx_layer("SIG", "Default", "Track", "B.Cu"),
            &ctx("GND", "Default", "Track")
        ));
        let e = parse_condition("A.Layer != 'In1.Cu' && A.Type == 'Track'").unwrap();
        assert!(eval_expr(
            &e,
            &ctx_layer("SIG", "Default", "Track", "B.Cu"),
            &ctx("GND", "Default", "Track")
        ));
        assert!(!eval_expr(
            &e,
            &ctx_layer("SIG", "Default", "Track", "In1.Cu"),
            &ctx("GND", "Default", "Track")
        ));
        let e = parse_condition("A.Layer == B.Layer").unwrap();
        assert!(uses_b(&e) && uses_layer(&e));
        assert!(eval_expr(
            &e,
            &ctx_layer("SIG", "Default", "Track", "F.Cu"),
            &ctx_layer("GND", "Default", "Track", "F.Cu")
        ));
        assert!(!eval_expr(
            &e,
            &ctx_layer("SIG", "Default", "Track", "F.Cu"),
            &ctx_layer("GND", "Default", "Track", "B.Cu")
        ));
        let e = parse_condition("A.Layer == '*.Cu'").unwrap();
        assert!(eval_expr(
            &e,
            &ctx_layer("SIG", "Default", "Track", "In1.Cu"),
            &ctx("GND", "Default", "Track")
        ));
        assert!(!uses_layer(&parse_condition("A.NetName == 'SIG'").unwrap()));

        assert!(parse_condition("A.intersectsArea('underFPGA')").is_err());
        assert!(parse_condition("A.fromTree('IC14-*','IC13-*')").is_err());
        assert!(parse_condition("A.fromTo('IC14-*','IC13-*')").is_err());
    }

    #[test]
    fn parses_length_units() {
        assert!((parse_length_value("0.5mm").unwrap() - 0.5).abs() < 1e-9);
        assert!((parse_length_value("20mil").unwrap() - 0.508).abs() < 1e-9);
        assert!((parse_length_value("1in").unwrap() - 25.4).abs() < 1e-9);
        assert!((parse_length_value("100um").unwrap() - 0.1).abs() < 1e-9);
        assert!(parse_length_value("abc").is_none());
    }
}
