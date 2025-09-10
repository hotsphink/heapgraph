use std::env;
use std::fs::File;

mod cc_log;
mod string_intern;

use cc_log::CCLog;

fn main() {
    if env::args().len() < 2 {
        println!("Usage: gc_census <gc heap dump filename>");
        return;
    }

    let file_name = env::args().nth(1).unwrap();

    let f = match File::open(file_name) {
        Ok(file) => file,
        Err(err) => return println!("File error: {}", err),
    };

    println!("Parsing file.");
    match CCLog::parse(f) {
        Ok(gc_log) => {}
        Err(e) => {
            println!("{}", e);
        }
    }
}
