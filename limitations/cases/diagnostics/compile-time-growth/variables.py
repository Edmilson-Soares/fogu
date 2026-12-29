# n variables of one function, each used once. usage: variables.py fg|rs|c n
import sys
kind, n = sys.argv[1], int(sys.argv[2])
let, use, start, end = {
    "fg": ("const v{0} = {0}", "f(v{0})", "fn f(x: int) { }\nfn main() {", "}"),
    "rs": ("let v{0} = {0};", "f(v{0});", "fn f(_: i64) {}\nfn main() {", "}"),
    "c": ("long v{0} = {0};", "f(v{0});", "static void f(long x) { (void)x; }\nint main(void) {", "}"),
}[kind]
print("\n".join([start, *(let.format(i) for i in range(n)), *(use.format(i) for i in range(n)), end]))
