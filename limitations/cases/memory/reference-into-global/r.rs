struct Config { name: String }
fn reload(c: &mut Config) { c.name = "changed".to_string(); }
fn main() {
    let mut config = Config { name: format!("original {}", 1) };
    let r = &config.name;
    reload(&mut config);
    println!("{r}");
}
