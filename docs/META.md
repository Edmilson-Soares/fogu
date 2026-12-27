# Fogu Meta 0.1: struct reflection and one built-in derive

**Status: proposed. Nothing in this document is implemented.** It was written against Fogu 0.9.0-beta.1.
`SPECIFICATION.md` leaves reflection and macros out of the first cycle; this is work for after it.

Fogu Meta lets the compiler read the structs of a program, with their resolved types, and generate declarations from them.
Version 0.1 has one transformation, `@derive(Describe)`, written in Rust inside the compiler. It does not run Meta code written by the user, so it needs no interpreter, JIT, sandbox or runtime.

## 1. Principles

1. The type checker is the only authority on types. Meta reads what it resolved and never computes types itself.
2. Generated code goes through the same type and ownership checks as handwritten code.
3. The same source, compiler version and options give the same generated code.
4. An error in generated code points to a place in the user's source.
5. A program without `@derive` compiles exactly as before.

## 2. Scope

| In 0.1 | Not in 0.1 |
|---|---|
| Internal reflection of structs: name, fields, resolved types, order, position | A public `fogu:meta` module |
| `@derive(Describe)` on a struct | Any other derive or annotation |
| Name collisions and errors with a location | User-defined macros and DSLs |
| | Reflection of functions, methods, modules, enums or generics |
| | Reflection at run time |

Enums and generic structs do not exist in the language yet.

## 3. `@derive(Describe)`

### Syntax

This is new syntax: today the lexer refuses `@`.

```
@derive(Describe)
struct User {
    id: int
    name: String
    active: bool
}
```

`@derive(...)` goes immediately before `struct`. In 0.1 the only name it accepts is `Describe`, once.

### Expansion

The compiler adds one method to the struct. The example is equivalent to this, which is valid Fogu today:

```
struct User {
    id: int
    name: String
    active: bool

    fn describe(): str {
        return "struct User { id: int, name: String, active: bool }"
    }
}
```

The method describes the declaration, not the value: every `User` gives the same text. Printing the values of the fields would be another derive.

### Output format

- `struct <Name> { <field>: <type>, ... }`, on one line, with the fields in the order of the declaration. A struct without fields gives `struct <Name> {}`.
- Types are written as the checker names them in error messages: `int`, `list<int>`, `String?`, `map<str, int>`. A field without an annotation (`y = 3`) shows its inferred type.
- Names are those of the source. The internal suffix of names from imported modules (`$m2`) never appears.
- Default values are not included.

### Errors

| Case | Result |
|---|---|
| `@derive(Other)` | error at `Other`: unknown derive |
| `@derive()`, or `Describe` twice | error at the derive |
| `@derive` before anything but a `struct` | error at the derive |
| the struct already has a field or a method `describe` | error at that field or method, with a note giving the line of the derive |

Every type that a struct field can have today is supported, so there is no "unsupported field type" error. Fields cannot be `str` or `&T`; the checker already refuses them.

## 4. Where it goes in the compiler

The pipeline keeps its phases. The derive is expanded inside type checking, between resolving the fields and checking the bodies:

```
source → lexer → parser → modules → types ─────────────────────────→ ownership → Fogu IR → LLVM
                                    ├ resolve the fields of the structs
                                    ├ expand the derives               (new)
                                    └ check the bodies of functions
```

What the compiler already does, and what is missing:

| Need | Today | To do |
|---|---|---|
| Resolved field types | `methods` in `src/frontend/check.rs` resolves them before any body is checked | read them there |
| Adding a method | the same function turns methods into functions `Name.method(self: &Name)` | add the generated one in the same way |
| Checking code that nobody calls | functions whose parameters all have a type are checked without calls; `describe` only has `self`, which has one | nothing |
| Name collisions | a repeated method, or a method with the name of a field, is refused | say that it comes from the derive |
| File and position | a `Span` is unique among all the files of the program, and `Sources` finds its file | give the generated code the span of the derive |
| Syntax | none | `@` in the lexer; the derive in the parser and in `Struct` in the AST |

A function with a parameter without a type is only checked when it is called. A future derive must therefore write the type of every parameter it generates.

## 5. Limits

`Describe` generates one method for each struct, and its text grows with the declaration. It is not recursive and reads nothing but the struct: no files, network, environment or clock. It needs no limits of its own.

One existing limit matters: the checker accepts at most 2000 function instances in a program, and each derive uses one. The error it gives, "annotate the parameter types", would mislead someone whose program reaches it because of derives.

## 6. Tools

- `fogu check --json` reports derive errors like any other error, so the VS Code extension shows them without a type resolver of its own.
- The extension needs highlighting for `@derive`, and `describe` in the completions of the struct.
- `fogu lsp` does not exist in this version, and this proposal does not depend on it.

## 7. Milestones

The prefix avoids confusion with M0 to M7 of the language.

| Milestone | Delivery | Done when |
|---|---|---|
| META-1 | `@derive(...)` in the lexer, parser and AST | the syntax errors of section 3 have tests |
| META-2 | expansion of `Describe` | every test of section 8 passes, in JIT and native |
| META-3 | VS Code, documentation, measurement of compile time | programs without derives show no measurable difference |

## 8. Tests

1. Fields of each kind: primitive, `String`, list, map, optional, array, another struct, and one with an inferred type.
2. A struct without fields.
3. A struct from an imported module: the output has no internal suffix.
4. Two modules with a struct of the same name, both with the derive.
5. Each error of section 3, with its file, line and column.
6. `describe` never called: the program compiles.
7. Two compilations of the same program give the same Fogu IR.
8. The existing suite passes, and the Fogu IR of programs without derives does not change.

## 9. Later, in separate proposals

- **More derives**, such as one that prints values. This is the first step that generates code depending on the types of the fields.
- **`--emit generated`**, to see the generated code. It becomes useful when a derive produces more than a constant text.
- **User-defined macros.** They need decisions on how Meta code runs, what it receives and returns, hygiene, order of expansion, recursion, and limits of time and memory.
- **DSLs.** They need decisions on the grammar, error recovery and positions, and must not change the base language silently.
