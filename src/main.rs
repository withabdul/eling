mod cli;

fn main() {
    if let Err(err) = cli::run() {
        eprintln!("eling error: {err}");
        std::process::exit(1);
    }
}
