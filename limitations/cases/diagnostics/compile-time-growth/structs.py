# n structs, each with two fields of the one before and a default value for them. usage: structs.py fg|rs n
import sys
kind, n = sys.argv[1], int(sys.argv[2])
if kind == "fg":
    print("struct S0 { a: int = 1 }")
    print("\n".join(f"struct S{i} {{\n a: S{i-1} = new S{i-1}()\n b: S{i-1} = new S{i-1}()\n}}" for i in range(1, n)))
    print(f"fn main() {{ const s = new S{n-1}() print(1) }}")
else:
    print("#[derive(Default)] pub struct S0 { pub a: i64 }")
    print("\n".join(f"#[derive(Default)] pub struct S{i} {{ pub a: Box<S{i-1}>, pub b: Box<S{i-1}> }}" for i in range(1, n)))
    print(f"fn main() {{ let _s = S{n-1}::default(); println!(\"1\"); }}")
