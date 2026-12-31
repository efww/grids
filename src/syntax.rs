use std::ops::Range;

// ---------- F3 on source code: which parts of a line are comments, strings, keywords, numbers ----------
// shortcut: judged line by line from marks, not parsed (a quote in a JS regex, a heredoc or a nested comment can
// colour wrong; the text itself never changes), a real lexer per language if that is ever not enough.

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Lang {
    None, // one colour
    C,
    Js,
    Rust,
    Py,
    Script, // # comments: shell, Ruby, Perl, make…
    Ps,
    Lua,
    Sql,
    Json,
    Conf, // # comments, name: or name =
    Ini,  // ; comments, [section], name=
    Css,
    Bat,
    Xml,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Ink {
    Comment,
    Str,
    Key, // keywords, tags, names of settings
    Num,
}

/// What a line leaves open for the next one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum State {
    Code,
    Until(&'static str, Ink), // a comment or string up to this mark
    Tag,                      // inside <…
}

pub(crate) type Span = (Range<usize>, Ink);

/// Only extensions whose marks are known; the rest stay in one colour.
pub(crate) fn lang_of(ext: &str) -> Lang {
    match ext {
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "cs" | "java" | "kt" | "kts" | "scala" | "groovy" | "gradle" | "swift" | "mm" | "dart" | "proto" => Lang::C,
        "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "go" => Lang::Js,
        "rs" => Lang::Rust,
        "py" | "pyw" => Lang::Py,
        "sh" | "bash" | "zsh" | "fish" | "rb" | "pl" | "pm" | "r" | "dockerfile" | "makefile" | "mk" | "cmake" | "tf" | "hcl" | "graphql" => Lang::Script,
        "ps1" | "psm1" | "psd1" => Lang::Ps,
        "lua" => Lang::Lua,
        "sql" => Lang::Sql,
        "json" | "jsonc" | "json5" | "ndjson" | "geojson" | "ipynb" => Lang::Json,
        "yaml" | "yml" | "toml" | "lock" | "conf" | "properties" | "env" | "gitignore" | "gitattributes" => Lang::Conf,
        "ini" | "cfg" | "inf" | "reg" | "editorconfig" => Lang::Ini,
        "css" | "scss" | "sass" | "less" => Lang::Css,
        "bat" | "cmd" => Lang::Bat,
        "xml" | "xaml" | "xsd" | "xsl" | "xslt" | "svg" | "plist" | "config" | "csproj" | "vcxproj" | "props" | "targets" | "manifest" => Lang::Xml,
        _ => Lang::None,
    }
}

struct Rules {
    line: &'static [&'static str],               // starts a comment to the end of the line
    anywhere: bool,                              // …also right after a letter; else only at the start or after a blank
    block: Option<(&'static str, &'static str)>, // a comment that may run over lines
    multi: &'static [&'static str],              // a string that may run over lines, the same mark at both ends
    quotes: &'static [u8],                       // a string only when it closes on its line (don't, unfinished ones)
    esc: u8,                                     // the next character is not a mark; 0: none
    names: bool,                                 // name: value files: names coloured, quotes only where a value starts
    any_case: bool,
    keys: &'static [&'static str],
}

const PLAIN: Rules = Rules { line: &[], anywhere: false, block: None, multi: &[], quotes: b"\"'", esc: b'\\', names: false, any_case: false, keys: &[] };
const C_LIKE: Rules = Rules { line: &["//"], anywhere: true, block: Some(("/*", "*/")), ..PLAIN };

const C_KEYS: &[&str] = &[
    "abstract", "async", "await", "bool", "boolean", "break", "byte", "case", "catch", "char", "class", "const", "continue", "default", "defer", "delete",
    "do", "double", "else", "enum", "extends", "extern", "false", "final", "finally", "float", "for", "foreach", "fun", "func", "goto", "guard", "if",
    "implements", "import", "in", "int", "interface", "internal", "let", "long", "namespace", "new", "nil", "null", "nullptr", "object",
    "override", "package", "private", "protected", "public", "readonly", "return", "short", "signed", "sizeof", "static", "string", "struct", "super",
    "switch", "template", "this", "throw", "throws", "true", "try", "typedef", "typename", "union", "unsigned", "using", "val", "var", "virtual", "void",
    "volatile", "when", "while",
];
const JS_KEYS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "defer", "delete", "do", "else", "enum", "export",
    "extends", "false", "finally", "for", "func", "function", "if", "implements", "import", "in", "instanceof", "interface", "let", "new", "nil",
    "null", "package", "private", "protected", "public", "readonly", "return", "static", "struct", "super", "switch", "this", "throw", "true",
    "try", "typeof", "undefined", "var", "void", "while", "yield",
];
const RUST_KEYS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let",
    "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while",
];
const PY_KEYS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "False", "finally", "for", "from",
    "global", "if", "import", "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "self", "True", "try", "while", "with",
    "yield",
];
const SCRIPT_KEYS: &[&str] = &[
    "begin", "break", "case", "class", "continue", "def", "do", "done", "elif", "else", "elsif", "end", "endif", "ensure", "esac", "export", "false",
    "fi", "for", "foreach", "function", "if", "in", "local", "module", "my", "nil", "require", "rescue", "return", "self", "set", "sub", "then", "true",
    "unless", "until", "use", "while", "yield",
];
const PS_KEYS: &[&str] = &[
    "begin", "break", "catch", "class", "continue", "do", "else", "elseif", "end", "enum", "exit", "filter", "finally", "for", "foreach", "function",
    "if", "in", "param", "process", "return", "switch", "throw", "trap", "try", "until", "using", "while",
];
const LUA_KEYS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in", "local", "nil", "not", "or", "repeat", "return",
    "then", "true", "until", "while",
];
const SQL_KEYS: &[&str] = &[
    "all", "alter", "and", "as", "begin", "between", "by", "case", "commit", "create", "default", "delete", "distinct", "drop", "else", "end", "exists",
    "foreign", "from", "group", "having", "in", "index", "inner", "insert", "into", "is", "join", "key", "left", "like", "limit", "not", "null", "on",
    "or", "order", "outer", "primary", "references", "right", "select", "set", "table", "then", "union", "unique", "update", "values", "view", "when",
    "where", "with",
];
const BAT_KEYS: &[&str] = &["call", "do", "echo", "else", "endlocal", "exit", "for", "goto", "if", "in", "not", "set", "setlocal"];

fn rules(lang: Lang) -> Rules {
    match lang {
        Lang::None | Lang::Xml => PLAIN,
        Lang::C => Rules { keys: C_KEYS, ..C_LIKE },
        Lang::Js => Rules { multi: &["`"], keys: JS_KEYS, ..C_LIKE },
        Lang::Rust => Rules { keys: RUST_KEYS, ..C_LIKE },
        Lang::Py => Rules { line: &["#"], multi: &["\"\"\"", "'''"], keys: PY_KEYS, ..PLAIN },
        Lang::Script => Rules { line: &["#"], keys: SCRIPT_KEYS, ..PLAIN },
        Lang::Ps => Rules { line: &["#"], block: Some(("<#", "#>")), esc: b'`', any_case: true, keys: PS_KEYS, ..PLAIN },
        Lang::Lua => Rules { line: &["--"], anywhere: true, block: Some(("--[[", "]]")), keys: LUA_KEYS, ..PLAIN },
        Lang::Sql => Rules { line: &["--"], anywhere: true, block: Some(("/*", "*/")), esc: 0, any_case: true, keys: SQL_KEYS, ..PLAIN },
        Lang::Json => Rules { names: true, keys: &["true", "false", "null"], ..C_LIKE },
        Lang::Conf => Rules { line: &["#"], names: true, keys: &["true", "false", "null"], ..PLAIN },
        Lang::Ini => Rules { line: &[";", "#"], names: true, any_case: true, keys: &["true", "false"], ..PLAIN },
        Lang::Css => Rules { line: &["//"], block: Some(("/*", "*/")), names: true, ..PLAIN },
        Lang::Bat => Rules { line: &["::"], quotes: b"\"", esc: 0, any_case: true, keys: BAT_KEYS, ..PLAIN },
    }
}

// Bytes of other scripts count as letters, so a piece never starts or ends inside a character.
fn wordy(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

fn run(b: &[u8], from: usize, of: impl Fn(u8) -> bool) -> usize {
    b[from..].iter().position(|&c| !of(c)).map_or(b.len(), |n| from + n)
}

// Just past the next `mark` from `i` on.
fn close_of(b: &[u8], mut i: usize, mark: &[u8], esc: u8) -> Option<usize> {
    while i < b.len() {
        if esc != 0 && b[i] == esc {
            i += 2;
        } else if b[i..].starts_with(mark) {
            return Some(i + mark.len());
        } else {
            i += 1;
        }
    }
    None
}

// Rust: 'x' and '\n' are characters, 'a without a close right after is a lifetime.
fn char_end(line: &str, i: usize) -> Option<usize> {
    let b = line.as_bytes();
    if b.get(i + 1) == Some(&b'\\') {
        return close_of(&b[..b.len().min(i + 12)], i + 3, b"'", 0); // up to '\u{10FFFF}'
    }
    let len = line[i + 1..].chars().next()?.len_utf8();
    (b.get(i + 1 + len) == Some(&b'\'')).then_some(i + len + 2)
}

// The [section] or the name before = or : that a settings line starts with.
fn name_of(lang: Lang, line: &str) -> Option<Range<usize>> {
    let mut t = line.trim_start();
    while let Some(item) = t.strip_prefix("- ") {
        t = item.trim_start();
    }
    let start = line.len() - t.len();
    if t.starts_with('[') && matches!(lang, Lang::Conf | Lang::Ini) {
        let word = t.trim_start_matches('[').starts_with(|c: char| c.is_alphabetic() || c == '_');
        let head = &t[..t.find(" #").unwrap_or(t.len())];
        return head.rfind(']').filter(|_| word || lang == Lang::Ini).map(|e| start..start + e + 1);
    }
    for (k, c) in t.bytes().enumerate() {
        let next = t.as_bytes().get(k + 1);
        match c {
            b'=' if lang != Lang::Css && lang != Lang::Json => return (k > 0).then_some(start..start + k),
            b':' if lang != Lang::Ini && next.is_none_or(u8::is_ascii_whitespace) => return (k > 0).then_some(start..start + k),
            b' ' | b'\t' if lang == Lang::Ini => {}
            b' ' | b'\t' => return t[k..].trim_start().starts_with(['=', ':']).then_some(start..start + k),
            b'-' | b'.' | b'/' | b'*' | b'@' | b'\\' | b'%' => {}
            c if wordy(c) => {}
            _ => return None,
        }
    }
    None
}

/// The coloured pieces of a line, in order and apart (byte ranges on character boundaries), and what it leaves open.
pub(crate) fn spans(lang: Lang, line: &str, state: State) -> (Vec<Span>, State) {
    let mut out = Vec::new();
    if lang == Lang::None {
        return (out, state);
    }
    let (r, b) = (rules(lang), line.as_bytes());
    let mut i = 0;
    if let State::Until(mark, ink) = state {
        let end = close_of(b, 0, mark.as_bytes(), if ink == Ink::Str && lang != Lang::Xml { r.esc } else { 0 });
        i = end.unwrap_or(b.len());
        if i > 0 {
            out.push((0..i, ink));
        }
        if end.is_none() {
            return (out, state);
        }
    }
    if lang == Lang::Xml {
        let state = xml(b, i, state == State::Tag, &mut out);
        return (out, state);
    }
    if let Some(name) = (r.names && i == 0).then(|| name_of(lang, line)).flatten() {
        i = name.end;
        out.push((name, Ink::Key));
    }
    while i < b.len() {
        let (c, rest) = (b[i], &b[i..]);
        let block = r.block.map(|(open, close)| (open, close, Ink::Comment));
        let multi = r.multi.iter().map(|&m| (m, m, Ink::Str));
        if let Some((open, close, ink)) = block.into_iter().chain(multi).find(|m| rest.starts_with(m.0.as_bytes())) {
            let end = close_of(b, i + open.len(), close.as_bytes(), if ink == Ink::Str { r.esc } else { 0 });
            out.push((i..end.unwrap_or(b.len()), ink));
            let Some(end) = end else { return (out, State::Until(close, ink)) };
            i = end;
            continue;
        }
        // an .ini value may be a colour, #fff: there # counts at the line's start only
        let fresh = if lang == Lang::Ini && c == b'#' { line[..i].trim().is_empty() } else { i == 0 || b[i - 1].is_ascii_whitespace() };
        if (r.anywhere || fresh) && r.line.iter().any(|m| rest.starts_with(m.as_bytes())) {
            out.push((i..b.len(), Ink::Comment));
            break;
        }
        if r.esc != 0 && c == r.esc {
            i += 2;
        } else if r.quotes.contains(&c) {
            let end = if lang == Lang::Rust && c == b'\'' {
                char_end(line, i)
            } else if !r.names || i == 0 || matches!(b[i - 1], b' ' | b'\t' | b':' | b'=' | b'[' | b',' | b'{' | b'(') {
                close_of(b, i + 1, &[c], r.esc)
            } else {
                None
            };
            let Some(end) = end else {
                i += 1;
                continue;
            };
            let name = r.names && line[end..].trim_start().starts_with([':', '=']);
            out.push((i..end, if name { Ink::Key } else { Ink::Str }));
            i = end;
        } else if lang == Lang::Css && matches!(c, b'@' | b'#') {
            let end = run(b, i + 1, |c| wordy(c) || c == b'-');
            if c == b'@' {
                out.push((i..end, Ink::Key));
            } else if matches!(end - i, 4 | 5 | 7 | 9) && b[i + 1..end].iter().all(u8::is_ascii_hexdigit) {
                out.push((i..end, Ink::Num));
            }
            i = end;
        } else if c.is_ascii_digit() {
            let mut end = i + 1;
            while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_' || b[end] == b'.' && b.get(end + 1).is_some_and(u8::is_ascii_digit)) {
                end += 1;
            }
            out.push((i..end, Ink::Num));
            i = end;
        } else if wordy(c) {
            let end = run(b, i, wordy);
            let word = &b[i..end];
            if lang == Lang::Bat && word.eq_ignore_ascii_case(b"rem") {
                out.push((i..b.len(), Ink::Comment));
                break;
            }
            // x.match, --if-exists: part of a longer name (0..end and ...this are not)
            let after = i > 0 && (b[i - 1] == b'-' || b[i - 1] == b'.' && !(i > 1 && b[i - 2] == b'.'));
            let before = b.get(end) == Some(&b'-') && b.get(end + 1).is_some_and(u8::is_ascii_alphabetic);
            let same = |k: &&str| if r.any_case { word.eq_ignore_ascii_case(k.as_bytes()) } else { word == k.as_bytes() };
            if !after && !before && r.keys.iter().any(same) {
                out.push((i..end, Ink::Key));
            }
            i = end;
        } else {
            i += 1;
        }
    }
    (out, State::Code)
}

// Tags, their quoted values, comments and CDATA, from byte i on.
fn xml(b: &[u8], mut i: usize, mut tag: bool, out: &mut Vec<Span>) -> State {
    while i < b.len() {
        let c = b[i];
        if tag {
            if let Some(end) = matches!(c, b'"' | b'\'').then(|| close_of(b, i + 1, &[c], 0)).flatten() {
                out.push((i..end, Ink::Str));
                i = end;
                continue;
            }
            if c == b'>' {
                // "/>" and "?>" whole, unless "</" already took the slash
                let two = i > 0 && matches!(b[i - 1], b'/' | b'?') && out.last().is_none_or(|l| l.0.end < i);
                out.push((i - two as usize..i + 1, Ink::Key));
                tag = false;
            }
            i += 1;
            continue;
        }
        let marks = [("<!--", "-->", Ink::Comment), ("<![CDATA[", "]]>", Ink::Str)];
        if let Some((open, close, ink)) = marks.into_iter().find(|m| b[i..].starts_with(m.0.as_bytes())) {
            let end = close_of(b, i + open.len(), close.as_bytes(), 0);
            out.push((i..end.unwrap_or(b.len()), ink));
            let Some(end) = end else { return State::Until(close, ink) };
            i = end;
        } else if c == b'<' && b.get(i + 1).is_some_and(|&n| matches!(n, b'/' | b'?' | b'!') || wordy(n) && !n.is_ascii_digit()) {
            let end = run(b, i + 2, |c| wordy(c) || matches!(c, b':' | b'-' | b'.'));
            out.push((i..end, Ink::Key));
            (i, tag) = (end, true);
        } else {
            i += 1;
        }
    }
    if tag { State::Tag } else { State::Code }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Each line's pieces as "c:" comment, "s:" string, "k:" keyword or name, "n:" number.
    fn seen(ext: &str, text: &str) -> Vec<Vec<String>> {
        let (lang, mut state) = (lang_of(ext), State::Code);
        let mut all = Vec::new();
        for line in text.lines() {
            let (got, next) = spans(lang, line, state);
            state = next;
            let mut at = 0;
            for (r, _) in &got {
                assert!(r.start >= at && r.end > r.start, "{ext}: {got:?} in {line:?}");
                at = r.end;
            }
            let mark = |ink| match ink {
                Ink::Comment => 'c',
                Ink::Str => 's',
                Ink::Key => 'k',
                Ink::Num => 'n',
            };
            all.push(got.into_iter().map(|(r, ink)| format!("{}:{}", mark(ink), &line[r])).collect());
        }
        all
    }

    #[test]
    fn syntax_line_by_group() {
        let rows: &[(&str, &str, &[&str])] = &[
            ("cs", "return x.match(\"a // b\", 0x1F); // 끝", &["k:return", "s:\"a // b\"", "n:0x1F", "c:// 끝"]),
            ("cpp", "this->x = 'a'; /* 한글 */ y = 1.5f;", &["k:this", "s:'a'", "c:/* 한글 */", "n:1.5f"]),
            ("js", "const u = 'http://x/'; // don't", &["k:const", "s:'http://x/'", "c:// don't"]),
            ("java", "var message = null;", &["k:var", "k:null"]),
            ("js", "let range = go(chan);", &["k:let"]),
            ("js", r#"let s ="a\"b", t = "open"#, &["k:let", r#"s:"a\"b""#]),
            ("rs", "fn f<'a>(x: &'a str, y: &'a str) -> char { '한' }", &["k:fn", "s:'한'"]),
            ("rs", r"let q = ['\'', '\n', '\u{1F600}'];", &["k:let", r"s:'\''", r"s:'\n'", r"s:'\u{1F600}'"]),
            ("rs", "for i in 0..10 {}", &["k:for", "k:in", "n:0", "n:10"]),
            ("py", "if a: print(f'# {a}😀') # 주석", &["k:if", "s:'# {a}😀'", "c:# 주석"]),
            ("sh", "if [ $# -gt 1 ]; then echo ${x#y} it\\'s; fi # end", &["k:if", "n:1", "k:then", "k:fi", "c:# end"]),
            ("ps1", "ForEach ($a in $b) { Test-If \"C:\\dir\\\" } <# x #> # y", &["k:ForEach", "k:in", "s:\"C:\\dir\\\"", "c:<# x #>", "c:# y"]),
            ("lua", "local s = '--' -- note", &["k:local", "s:'--'", "c:-- note"]),
            ("sql", "Select 'it''s' FROM t -- all", &["k:Select", "s:'it'", "s:'s'", "k:FROM", "c:-- all"]),
            ("json", r#"{"url": "http://x", "n": -1.5, "on": true}"#, &[r#"k:"url""#, r#"s:"http://x""#, r#"k:"n""#, "n:1.5", r#"k:"on""#, "k:true"]),
            ("yaml", "- name: don't stop, can't # why", &["k:name", "c:# why"]),
            ("yaml", "url: http://x/#a", &["k:url"]),
            ("toml", "[target.'cfg(windows)'.x] # y", &["k:[target.'cfg(windows)'.x]", "c:# y"]),
            ("toml", "이름 = \"값 # 아님\"", &["k:이름", "s:\"값 # 아님\""]),
            ("ini", "[.ShellClassInfo]", &["k:[.ShellClassInfo]"]),
            ("ini", "Back Color=#fff ; pale", &["k:Back Color", "c:; pale"]),
            ("ini", "# note = 1", &["c:# note = 1"]),
            ("reg", "\"Name\"=dword:00000001", &["k:\"Name\"", "n:00000001"]),
            ("css", "  color: #1a2b3c; /* x */", &["k:color", "n:#1a2b3c", "c:/* x */"]),
            ("css", "@import url(http://x/a.css);", &["k:@import"]),
            ("bat", "@echo off & set \"A=1\"", &["k:echo", "k:set", "s:\"A=1\""]),
            ("cmd", "REM set it", &["c:REM set it"]),
            ("xml", "<a:b c='1>2'>글 it's</a:b><br/><!-- x -->", &["k:<a:b", "s:'1>2'", "k:>", "k:</a:b", "k:>", "k:<br", "k:/>", "c:<!-- x -->"]),
            ("tex", "% \"x\" 1", &[]),
        ];
        for (ext, line, want) in rows {
            assert_eq!(seen(ext, line), [want.to_vec()], "{ext}: {line}");
        }
    }

    // What runs over lines: goes on into the next ones, and the code after its close is code again.
    #[test]
    fn syntax_over_lines() {
        assert_eq!(seen("c", "int a; /* 하나\n\n return */ return"), [vec!["k:int", "c:/* 하나"], vec![], vec!["c: return */", "k:return"]]);
        assert_eq!(seen("py", "\"\"\"문서\n# not a comment\n끝\"\"\" # c"), [vec!["s:\"\"\"문서"], vec!["s:# not a comment"], vec!["s:끝\"\"\"", "c:# c"]]);
        assert_eq!(seen("ts", "x = `a\n\\` b` + 1"), [vec!["s:`a"], vec!["s:\\` b`", "n:1"]]);
        assert_eq!(seen("xaml", "<Button\n  Name=\"x\" />\n<![CDATA[ <a>\n]]>t"), [vec!["k:<Button"], vec!["s:\"x\"", "k:/>"], vec!["s:<![CDATA[ <a>"], vec!["s:]]>"]]);
        // an unfinished one-line string ends with its line
        assert_eq!(seen("java", "s = \"open\nreturn"), [vec![], vec!["k:return"]]);
    }
}
