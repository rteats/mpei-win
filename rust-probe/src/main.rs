fn main() { if let Err(error) = mpei_rust_probe::run_cli() { eprintln!("STOP: {error}"); std::process::exit(1); } }
