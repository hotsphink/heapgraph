use std::env;
use std::fs::File;

extern crate fnv;
extern crate regex;

mod cc_log;
mod find_roots;
mod string_intern;

use cc_log::CCLog;

fn main() {
    if env::args().len() < 3 {
        println!("Need at least two arguments (file name, target object)");
        return;
    }

    let file_name = env::args().nth(1).unwrap();
    let mut target_string: &str = &env::args().nth(2).unwrap();

    let f = match File::open(file_name) {
        Ok(file) => file,
        Err(err) => return println!("File error: {}", err),
    };

    println!("Parsing file.");
    match CCLog::parse(f) {
        Ok(mut cc_log) => {
            if let Some(addr) = target_string.strip_prefix("0x") {
                target_string = addr;
            }
            let target = CCLog::atomize_addr(&target_string);

            println!("Finding roots.");
            find_roots::find_roots(&mut cc_log, target);
        }
        Err(e) => {
            println!("{}", e);
        }
    }
}
