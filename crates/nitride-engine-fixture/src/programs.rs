//! Engine programs, made up but always the same ones: a corpus for comparing
//! parsers with each other.

/// The `index`th program. Together, the first few use every construct.
pub fn program(index: u64) -> String {
    let mut writer = Writer {
        state: index.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2026_1216,
        out: String::new(),
        depth: 0,
    };
    for _ in 0..writer.below(3) {
        let path = writer.path();
        writer.add(&format!("use {path};\n"));
    }
    for _ in 0..1 + writer.below(2) {
        writer.type_declaration();
    }
    writer.out
}

/// `program` with one byte-sized mistake: something dropped, or something that
/// does not belong. It may still be a program.
pub fn damaged(program: &str, index: u64) -> String {
    let mut random = Writer {
        state: index.wrapping_mul(0xD134_2543_DE82_EF95) ^ 0x1216,
        out: String::new(),
        depth: 0,
    };
    let places: Vec<_> = program.char_indices().collect();
    let (at, removed) = places[random.below(places.len())];
    let insert = ["", "", ")", "{", "}", ";", "@", "\"", "/*"][random.below(9)];
    let mut damaged = program.to_owned();
    damaged.replace_range(at..at + removed.len_utf8(), insert);
    damaged
}

struct Writer {
    state: u64,
    out: String,
    depth: usize,
}

impl Writer {
    /// SplitMix64, below `count`.
    fn below(&mut self, count: usize) -> usize {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % count as u64) as usize
    }

    fn add(&mut self, text: &str) {
        self.out.push_str(text);
    }

    fn name(&mut self) -> &'static str {
        const NAMES: &[&str] = &["a", "b", "item", "total", "Café", "value2", "_x", "await2"];
        NAMES[self.below(NAMES.len())]
    }

    fn path(&mut self) -> String {
        let mut path = self.name().to_owned();
        for _ in 0..self.below(3) {
            path = format!("{path}.{}", self.name());
        }
        path
    }

    fn type_name(&mut self) -> String {
        let mut name = ["int", "string", "Box", "System.List"][self.below(4)].to_owned();
        if self.depth < 3 && self.below(4) == 0 {
            self.depth += 1;
            name = format!("{name}<{}, {}>", self.type_name(), self.type_name());
            self.depth -= 1;
        }
        if self.below(5) == 0 {
            name += "[]";
        }
        name
    }

    fn type_declaration(&mut self) {
        let name = self.name();
        self.add(&format!("type {name}"));
        if self.below(3) == 0 {
            self.add("<T, U>");
        }
        self.add(" {\n");
        for _ in 0..1 + self.below(4) {
            self.member();
        }
        self.add("}\n");
    }

    fn member(&mut self) {
        let (type_name, name) = (self.type_name(), self.name());
        match self.below(8) {
            0 => {
                let value = self.expression(0);
                self.add(&format!("  {type_name} {name} = {value};\n"));
            }
            1 => self.add(&format!("  {type_name} {name} {{ get; set; }} // both\n")),
            2 if self.depth == 0 => {
                self.depth += 1;
                self.type_declaration();
                self.depth -= 1;
            }
            kind => {
                let modifier = if kind == 3 { "async " } else { "" };
                let parameter = self.type_name();
                self.add(&format!(
                    "  {modifier}{type_name} {name}({parameter} a, int b) {{\n"
                ));
                for _ in 0..self.below(5) {
                    self.statement(0, kind == 3);
                }
                self.add("  }\n");
            }
        }
    }

    fn statement(&mut self, depth: usize, waits: bool) {
        let value = self.expression(0);
        let (type_name, name) = (self.type_name(), self.name());
        match self.below(if depth < 3 { 9 } else { 5 }) {
            0 => self.add(&format!("return {value};\n")),
            1 => self.add(&format!("{type_name} {name} = {value};\n")),
            2 if waits => self.add(&format!("{name} = await {name}({value});\n")),
            2 => self.add(&format!("{name} = {value}; /* set */\n")),
            3 => self.add(&format!("{name}: return;\n")),
            4 => self.add(&format!("{name}.{name}({value}, {value})[0];\n")),
            5 => {
                self.add("{ ");
                self.statement(depth + 1, waits);
                self.add("}\n");
            }
            6 => {
                self.add(&format!("while ({value}) "));
                self.statement(depth + 1, waits);
            }
            kind => {
                self.add(&format!("if ({value}) "));
                self.statement(depth + 1, waits);
                if kind == 8 {
                    self.add("else ");
                    self.statement(depth + 1, waits);
                }
            }
        }
    }

    fn expression(&mut self, depth: usize) -> String {
        let name = self.name();
        if depth > 3 {
            return name.to_owned();
        }
        let mut next = || self.expression(depth + 1);
        let (left, right) = (next(), next());
        let third = next();
        match self.below(18) {
            0 => name.to_owned(),
            1 => "12.5".to_owned(),
            2 => "\"text é\"".to_owned(),
            3 => "true".to_owned(),
            4 => format!("(a, b) => {left}"),
            5 => format!("from x in ({left}) where ({right}) select {third}"),
            6 => format!("$\"\"sum {{{name}[0] + 1}} of \"it\" here\"\""),
            7 => format!("{name}<int, Box<string>>({left})"),
            8 => format!("new Box<int>({left}, {right})"),
            9 => format!("(int)({left})"),
            10 => format!("(Box<T>){name}"),
            11 => format!("({left})"),
            12 => format!("{name}.{name}({left})[{right}]"),
            13 => format!("-{name} * ({left}) + {name}"),
            14 => format!("{name} < {name} && {name} > ({left})"),
            15 => format!("({left}) ? ({right}) : {third}"),
            16 => format!("!({left}) || {name} == {name}"),
            _ => format!("{name} - 1 <= ({right})"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::LANGUAGE;
    use nitride_core::{Limits, parse};
    use std::collections::BTreeSet;

    #[test]
    fn programs_parse_and_use_every_rule() {
        let mut used = BTreeSet::new();
        for index in 0..200 {
            let source = program(index);
            assert_eq!(source, program(index));
            let tree = parse(&LANGUAGE, &source, Limits::default())
                .unwrap_or_else(|e| panic!("{index}: {e:?}\n{source}"));
            used.extend(tree.nodes.iter().map(|n| n.rule));
        }
        let unused: Vec<_> = (LANGUAGE.rules.iter().enumerate())
            .filter(|(id, rule)| !rule.alias && !used.contains(&(*id as u16)))
            .map(|(_, rule)| rule.name)
            .collect();
        // Parts of a name, and the choice every expression goes through.
        assert_eq!(unused, ["Engine.IdStart", "Engine.IdPart", "Engine.Expr"]);
    }

    #[test]
    fn damage_makes_both_errors_and_programs() {
        let accepted = (0..200).filter(|index| {
            let source = damaged(&program(*index), *index);
            parse(&LANGUAGE, &source, Limits::default()).is_ok()
        });
        let accepted = accepted.count();
        assert!((20..180).contains(&accepted), "{accepted}");
    }
}
