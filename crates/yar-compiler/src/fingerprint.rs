//! Identifies what a function can do from the LLVM IR that it reaches.

use std::collections::HashMap;

use sha2::{Digest, Sha256};

use crate::manifest::hex_lower;

/// Globals with text that only a failing test uses.
pub(crate) const FAILURE_TEXT_PREFIX: &str = "yar_failure.";

/// The definitions of a module by name, with the `@` or `%`.
pub(crate) struct Module<'a> {
    definitions: HashMap<&'a str, &'a str>,
}

impl<'a> Module<'a> {
    pub(crate) fn parse(ir: &'a str) -> Self {
        let mut definitions = HashMap::new();
        let mut rest = ir;
        while !rest.is_empty() {
            let line = rest.find('\n').map_or(rest.len(), |end| end + 1);
            let is_function = rest.starts_with("define ");
            let end = if is_function {
                rest.find("\n}\n").map_or(rest.len(), |end| end + 3)
            } else {
                line
            };
            let name = if is_function {
                rest[..line]
                    .find('@')
                    .map(|start| &rest[start..name_end(rest, start)])
            } else if rest.starts_with(['@', '%']) {
                Some(&rest[..name_end(rest, 0)])
            } else {
                None
            };
            if let Some(name) = name {
                definitions.insert(name, &rest[..end]);
            }
            rest = &rest[end..];
        }
        Self { definitions }
    }

    /// Hashes the code that the functions reach. Names do not count, so an edit
    /// elsewhere that renumbers globals keeps the fingerprint. Returns `None`
    /// when the code can observe or change something outside the program, or
    /// when its result can depend on scheduling.
    pub(crate) fn fingerprint(&self, roots: &[String]) -> Option<String> {
        let mut found = Vec::new();
        let mut numbers = HashMap::new();
        for root in roots {
            let (name, _) = self
                .definitions
                .get_key_value(format!("@{root}").as_str())?;
            number(name, &mut numbers, &mut found);
        }
        let mut hasher = Sha256::new();
        let mut next = 0;
        while let Some(name) = found.get(next).copied() {
            next += 1;
            let text = self.definitions[name];
            let mut copied = 0;
            let mut at = 0;
            while let Some(offset) = text[at..].find(['@', '%', '"']) {
                let start = at + offset;
                if text[start..].starts_with('"') {
                    // The bytes of a constant can look like a name.
                    at = text[start + 1..]
                        .find('"')
                        .map_or(text.len(), |end| start + 1 + end + 1);
                    continue;
                }
                let end = name_end(text, start);
                let used = &text[start..end];
                at = end;
                if self.definitions.contains_key(used) {
                    hasher.update(&text[copied..start]);
                    hasher.update([0]);
                    if !used[1..].starts_with(FAILURE_TEXT_PREFIX) {
                        hasher.update(number(used, &mut numbers, &mut found).to_le_bytes());
                    }
                    copied = end;
                } else if used.starts_with('@') && !is_pure(&used[1..]) {
                    return None;
                }
            }
            hasher.update(&text[copied..]);
            hasher.update([1]);
        }
        Some(hex_lower(&hasher.finalize()))
    }
}

fn number<'a>(name: &'a str, numbers: &mut HashMap<&'a str, u64>, found: &mut Vec<&'a str>) -> u64 {
    let next = found.len() as u64;
    *numbers.entry(name).or_insert_with(|| {
        found.push(name);
        next
    })
}

fn name_end(text: &str, start: usize) -> usize {
    text[start + 1..]
        .find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '_' | '.' | '$' | '-'))
        .map_or(text.len(), |end| start + 1 + end)
}

/// Whether a runtime function depends only on its arguments and the memory of
/// the program.
fn is_pure(name: &str) -> bool {
    matches!(
        name,
        "yar_alloc"
            | "yar_free"
            | "yar_retain"
            | "yar_panic"
            | "yar_chan_release"
            | "yar_pointer_check"
            | "yar_i32_divrem_check"
            | "yar_i64_divrem_check"
            | "yar_shift_fail"
            | "yar_array_index_check"
            | "yar_slice_index_check"
            | "yar_slice_range_check"
            | "llvm.memcpy.p0.p0.i64"
    ) || ["yar_str_", "yar_to_str_", "yar_sb_", "yar_box_", "yar_map_"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(ir: &str) -> Option<String> {
        Module::parse(ir).fingerprint(&["yar.main.t".to_string()])
    }

    const BASE: &str = "%yar.struct.A = type { i64 }
@yar.str.4 = constant [2 x i8] c\"@yar.main.helper\\00\"
@yar_failure.1 = constant %yar.str { ptr null, i64 9 }

define i32 @yar.main.t(ptr %arg.x) {
entry:
  %load.1 = load %yar.struct.A, ptr @yar.str.4
  %text = load %yar.str, ptr @yar_failure.1
  %call = call i32 @yar.main.helper(i32 1)
  ret i32 %call
}

define i32 @yar.main.helper(i32 %arg.x) {
entry:
  call void @yar_pointer_check(ptr null)
  ret i32 1
}

define i32 @yar.main.unused() {
entry:
  call void @yar_print(ptr null, i64 0)
  ret i32 5
}
";

    #[test]
    fn ignores_what_the_function_cannot_reach() {
        let base = of(BASE);
        assert!(base.is_some());
        for (from, to) in [
            ("ret i32 5", "ret i32 6"),
            ("yar.str.4", "yar.str.7"),
            ("@yar.main.helper(", "@yar.main.other("),
            ("i64 9", "i64 10"),
            ("yar_failure.1", "yar_failure.2"),
        ] {
            assert_eq!(of(&BASE.replace(from, to)), base, "{from}");
        }
    }

    #[test]
    fn follows_every_change_that_the_function_can_reach() {
        let base = of(BASE);
        for (from, to) in [
            ("ret i32 1", "ret i32 2"),
            ("i32 1)", "i32 2)"),
            ("{ i64 }", "{ i32 }"),
            ("c\"@yar.main.helper", "c\"@yar.main.unused"),
        ] {
            let changed = of(&BASE.replace(from, to));
            assert!(changed.is_some() && changed != base, "{from}");
        }
    }

    #[test]
    fn has_no_fingerprint_for_code_with_outside_effects() {
        for name in [
            "yar_print",
            "yar_fs_read_file",
            "yar_time_now_unix_nanoseconds",
            "yar_env_lookup",
            "yar_taskgroup_spawn",
            "yar_unknown",
        ] {
            assert_eq!(of(&BASE.replace("yar_pointer_check", name)), None, "{name}");
        }
        assert_eq!(
            Module::parse(BASE).fingerprint(&["yar.main.none".to_string()]),
            None
        );
    }
}
