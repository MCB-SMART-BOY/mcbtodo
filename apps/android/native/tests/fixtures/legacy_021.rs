fn main() {
    let root = std::env::args().nth(1).unwrap();
    let request = std::env::args().nth(2).unwrap();
    println!(
        "{}",
        mcbtodo_mobile::dispatch(std::path::Path::new(&root), &request)
    );
}
