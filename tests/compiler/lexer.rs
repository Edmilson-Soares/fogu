use super::*;
use fogu::frontend::lexer::{lex, Part, Tok, Tok::*};

fn kinds(src: &str) -> Vec<Tok> {
    let tokens = lex(src).unwrap_or_else(|d| panic!("{}", d.render("t.fg", src)));
    let (end, rest) = tokens.split_last().unwrap();
    assert_eq!((&end.tok, end.span.start, end.span.end), (&Eof, src.len(), src.len()), "{src}");
    rest.iter().map(|t| t.tok.clone()).collect()
}

fn word(s: &str) -> Tok {
    Ident(s.to_string())
}

#[test]
fn words_and_operators() {
    // keywords are words; the parser gives them their meaning
    let expected = vec![
        word("fn"), word("f"), Punct("("), word("a"), Punct(":"), word("int"), Punct(")"), Punct("{"), word("variable"), Punct("="),
        word("_x1"), Punct("}"),
    ];
    assert_eq!(kinds("fn f(a: int) { variable = _x1 }"), expected);
    // separated, every operator is one token
    let all = [
        "<<=", ">>=", "...", "**", "==", "!=", "<=", ">=", "<-", "&&", "||", "<<", ">>", "->", "=>", "??", "?.", "+=", "-=", "*=",
        "/=", "%=", "&=", "|=", "^=", "..", "+", "-", "*", "/", "%", "=", "!", "<", ">", "|", "&", "^", "~", "?", "(", ")", "{", "}",
        "[", "]", ",", ";", ":", ".",
    ];
    assert_eq!(kinds(&all.join(" ")), all.map(Punct));
}

#[test]
fn the_longest_operator_wins() {
    for (src, expected) in [
        ("a**=b", vec![word("a"), Punct("**"), Punct("="), word("b")]),
        ("a<-1", vec![word("a"), Punct("<-"), Int(1)]),
        ("a< -1", vec![word("a"), Punct("<"), Punct("-"), Int(1)]),
        ("x???", vec![word("x"), Punct("??"), Punct("?")]),
        ("f()?.g", vec![word("f"), Punct("("), Punct(")"), Punct("?."), word("g")]),
        ("!!a", vec![Punct("!"), Punct("!"), word("a")]),
        ("a===b", vec![word("a"), Punct("=="), Punct("="), word("b")]),
        ("list<list<int>>", vec![word("list"), Punct("<"), word("list"), Punct("<"), word("int"), Punct(">>")]),
    ] {
        assert_eq!(kinds(src), expected, "{src}");
    }
}

#[test]
fn numbers() {
    for (src, expected) in [
        ("0", vec![Int(0)]),
        ("1_000_000", vec![Int(1_000_000)]),
        ("0xFf_0", vec![Int(0xff0)]),
        ("0B101", vec![Int(5)]),
        ("18446744073709551615", vec![Int(u64::MAX)]),
        ("1.5", vec![Float(1.5)]),
        ("2e3 1.5E-2 1e+2", vec![Float(2000.0), Float(0.015), Float(100.0)]),
        // the point belongs to the number only before a digit
        ("0..10", vec![Int(0), Punct(".."), Int(10)]),
        ("1.abs", vec![Int(1), Punct("."), word("abs")]),
        ("1.2.3", vec![Float(1.2), Punct("."), Int(3)]),
        ("2exp", vec![Int(2), word("exp")]),
        ("10ms 2s 3m 1h 5us 7ns 1.5s", vec![
            Duration(10_000_000), Duration(2_000_000_000), Duration(180_000_000_000), Duration(3_600_000_000_000), Duration(5000),
            Duration(7), Duration(1_500_000_000),
        ]),
        ("1d 5µs 0.5ms", vec![Duration(86_400_000_000_000), Duration(5000), Duration(500_000)]),
        ("10msx", vec![Int(10), word("msx")]),
        // the sign is an operator
        ("-1", vec![Punct("-"), Int(1)]),
    ] {
        assert_eq!(kinds(src), expected, "{src}");
    }
}

#[test]
fn strings_and_escapes() {
    assert_eq!(kinds(r#""a\n\t\r\\\"\$\u{e9}\u{1F600}" 'it"s' "it's""#), vec![
        Str("a\n\t\r\\\"$é\u{1F600}".into()), Str("it\"s".into()), Str("it's".into()),
    ]);
    assert_eq!(kinds("\"Café, naïve çã\" \"\" 'two\nlines'"), vec![
        Str("Café, naïve çã".into()), Str(String::new()), Str("two\nlines".into()),
    ]);
    // `${` only means something between backquotes
    assert_eq!(kinds("\"${a}\""), vec![Str("${a}".into())]);
}

#[test]
fn templates_hold_the_tokens_of_their_expressions() {
    let parts = |src: &str| -> Vec<Result<String, Vec<Tok>>> {
        let tokens = kinds(src);
        let [Template(parts)] = &tokens[..] else { panic!("{src}") };
        parts
            .iter()
            .map(|p| match p {
                Part::Lit(s) => Ok(s.clone()),
                Part::Code(tokens) => Err(tokens.iter().map(|t| t.tok.clone()).collect()),
            })
            .collect()
    };
    let text = |s: &str| Ok(s.to_string());
    assert_eq!(parts("``"), vec![text("")]);
    assert_eq!(parts("`a`"), vec![text("a")]);
    assert_eq!(parts("`á ${x}${1}!`"), vec![text("á "), Err(vec![word("x"), Eof]), Err(vec![Int(1), Eof]), text("!")]);
    assert_eq!(parts(r"`\${x} $ {`"), vec![text("${x} $ {")]);
    // braces, strings and templates inside the expression do not end it
    assert_eq!(
        parts("`${ {a: \"}\"} }`"),
        vec![Err(vec![Punct("{"), word("a"), Punct(":"), Str("}".into()), Punct("}"), Eof])]
    );
    let nested = parts("`${`<${x}>`}`");
    let [Err(inner)] = &nested[..] else { panic!() };
    assert!(matches!(&inner[..], [Template(p), Eof] if p.len() == 3), "{inner:?}");
}

#[test]
fn positions_are_bytes_of_the_file() {
    let src = "\u{FEFF}é = `a${ b }c` // x\n\"ç\" /* ã */ 10ms";
    let tokens = lex(src).unwrap();
    let texts: Vec<&str> = tokens.iter().map(|t| &src[t.span.start..t.span.end]).collect();
    assert_eq!(texts, ["é", "=", "`a${ b }c`", "\"ç\"", "10ms", ""]);
    // also inside a template, where the columns of the errors come from
    let Template(parts) = &tokens[2].tok else { panic!() };
    let Part::Code(code) = &parts[1] else { panic!("{parts:?}") };
    assert_eq!(&src[code[0].span.start..code[0].span.end], "b");
}

#[test]
fn line_breaks_are_recorded_even_inside_comments() {
    let t = lex("a b\nc /* x\ny */ d // z\n-e /* w */ f").unwrap();
    let nl: Vec<bool> = t.iter().map(|t| t.nl).collect();
    // a b | c | d | - e f end
    assert_eq!(nl, [false, false, true, true, true, false, false, true]);
}

#[test]
fn comments() {
    assert_eq!(kinds("a // x\n/* b\n c */ d /* e */ // end"), vec![word("a"), word("d")]);
    // they do not nest: the first `*/` closes
    assert_eq!(kinds("/* /* */ * /"), vec![Punct("*"), Punct("/")]);
    assert_eq!(kinds("/**/ \"// text\" /***/"), vec![Str("// text".into())]);
}

#[test]
fn names_may_have_letters_of_any_language() {
    assert_eq!(kinds("ação_1 变量 été"), vec![word("ação_1"), word("变量"), word("été")]);
}

#[test]
fn errors_say_what_and_where() {
    for (src, message, start) in [
        ("a = 99999999999999999999999", "integer literal is too large", 4),
        ("18446744073709551616", "integer literal is too large", 0),
        ("0x", "invalid integer literal", 0),
        ("0b2", "invalid integer literal", 0),
        ("0x1ffffffffffffffff", "invalid integer literal", 0),
        ("é \"abc", "unterminated string", 3),
        ("'abc\"", "unterminated string", 0),
        ("\"abc\\", "unterminated string", 0),
        ("`abc", "unterminated string", 0),
        ("\"a\\qb\"", "unknown escape sequence", 0),
        ("\"a\\0\"", "a text cannot have a byte 0: it ends the texts of C. Use 'bytes'", 0),
        ("\"\\u41\"", "expected `{` after `\\u`", 0),
        ("\"\\u{110000}\"", "invalid unicode escape", 0),
        ("\"\\u{0}\"", "invalid unicode escape", 0),
        ("\"\\u{zz}\"", "invalid unicode escape", 0),
        ("\"a\0b\"", "NUL byte in string", 0),
        ("`a${b`", "unterminated `${` in template string", 0),
        ("`a${ $ }`", "unexpected character", 5),
        ("a $", "unexpected character", 2),
        ("á @b", "unexpected character", 3),
        ("a #", "unexpected character", 2),
        ("x /* y", "unterminated block comment", 2),
    ] {
        let e = lex(src).expect_err(src);
        assert_eq!((e.message.as_str(), e.span.start), (message, start), "{src}");
    }
}
