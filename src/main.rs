use std::collections::HashMap;
use std::env;
use std::fs::File;
use std::io;
use std::io::Write;

extern crate fnv;
extern crate regex;

mod cc_log;
mod find_roots;
mod string_intern;

use cc_log::CCLog;

use crate::cc_log::{Addr, GraphNode};
use crate::string_intern::Atom;

fn js_lookup(log: &CCLog, node: &GraphNode, path: &[Atom]) -> Option<Addr> {
    let mut addr = Addr(0);
    let mut node = node;
    'component: for &child in path {
        for e in &node.edges {
            if e.label == child {
                node = log
                    .nodes
                    .get(&e.addr)
                    .expect("should only find valid addrs");
                addr = e.addr;
                continue 'component;
            }
        }
        return None;
    }
    Some(addr)
}

fn take_census(log: &CCLog) {
    // FIXME: Probably shouldn't panic if one of these Atoms is not found.
    let whole: HashMap<&str, &str> = HashMap::from([
        ("jitcode", "jitcode"),
        ("shape", "shape"),
        ("base_shape", "baseshape"),
        ("prop_map", "property map"),
        ("getter_setter", "accessor"),
        ("reg_exp_shared", "regexp"),
        ("Array <unknown object>", "array"),
        ("Function", "function"), // anonymous function?
    ]);
    let whole_atoms : HashMap<Atom, &str> = whole
        .iter()
        .map(|(&k, &n)| {
            (
                log.get_atom_for(k)
                    .unwrap_or_else(|| panic!("missing atom {}", k)),
                n,
            )
        })
        .collect();
    let prefixed = HashMap::from([
        ("symbol ", "symbol"),
        ("scope", "scope"),
        ("Function ", "function"),
        ("string ", "string"),
        ("substring ", "substring"),
        ("script ", "script"),
    ]);
    let suffixed = HashMap::from([
        (" <unknown object>", "object"),
    ]);

    let mut counts: HashMap<&str, usize> = HashMap::new();
    'node: for (_addr, node) in log.nodes.iter() {
        // label is an Atom.
        if let Some(&name) = whole_atoms.get(&node.label) {
            *counts.entry(name).or_insert(0) += 1;
            continue;
        }

        // label matches a known prefix.
        let label = log.atom_string(&node.label);
        for (&prefix, &key) in prefixed.iter() {
            if label.starts_with(prefix) {
                *counts.entry(key).or_insert(0) += 1;
                continue 'node;
            }
        }

        // label matches a known suffix.
        for (&suffix, &key) in suffixed.iter() {
            if label.ends_with(suffix) {
                *counts.entry(key).or_insert(0) += 1;
                continue 'node;
            }
        }

        println!("Unknown: {}", label);
    }

    let mut items : Vec<_> = counts.iter().collect();
    items.sort_by(|a, b| a.1.cmp(b.1));
    for (&label, &count) in items {
        println!("{} {:?}", count, label);
    }
}

fn take_obj_census(log: &CCLog) {
    let constructor_path: Vec<Atom> = ["base", "baseshape_proto", "constructor"]
        .into_iter()
        .map(|s| {
            log.get_atom_for(s)
                .unwrap_or_else(|| panic!("should find {}!", s))
        })
        .collect();

    // Oops. No go.
    let proto_path: Vec<Atom> = ["base", "baseshape_proto"]
        .into_iter()
        .map(|s| {
            log.get_atom_for(s)
                .unwrap_or_else(|| panic!("should find {}!", s))
        })
        .collect();

    // Construct a mapping from shape addr => Atom for object "type" description string
    let shape_label = log.get_atom_for("shape").expect("shape atom");
    let mut shapes: HashMap<Addr, Addr> = HashMap::new();
    for (addr, node) in log.nodes.iter() {
        if node.label == shape_label {
            if let Some(ctor) = js_lookup(log, node, constructor_path.as_slice()) {
                // ctor will be something like the address of a node with label "Function Object" or "Function CType"
                shapes.insert(*addr, ctor);
            } else if let Some(proto) = js_lookup(log, node, proto_path.as_slice()) {
                shapes.insert(*addr, proto);
            } else {
                // TODO: Get the clasp->name? Or will that be done for us already?
            }
        }
    }

    let mut counts: HashMap<Atom, u64> = HashMap::new(); // FIXME
    let shape_path = [shape_label];
    for (_addr, node) in log.nodes.iter() {
        if log.atom_string(&node.label).starts_with("Object <")
            || log.atom_string(&node.label).contains("<unknown object>")
        {
            if let Some(shape) = js_lookup(log, node, &shape_path) {
                let group_name = if let Some(ctor) = shapes.get(&shape) {
                    log.nodes.get(ctor).unwrap().label
                } else {
                    0
                };
                *counts.entry(group_name).or_insert(0) += 1;
            }
        }
    }

    for (atom, count) in counts.iter() {
        let label = log.atom_string(atom);
        let mut desc = label;
        if let Some(ctor) = desc.strip_prefix("Function ") {
            desc = ctor.to_owned() + " instance";
        }
        println!("{} {:?}", count, desc);
    }
}

fn eat_required<'a>(args: &mut Vec<&'a str>) -> Option<&'a str> {
    if args.is_empty() {
        None
    } else {
        Some(args.remove(0))
    }
}

fn eat_arg(args: &mut Vec<&str>, name: &str) -> bool {
    if let Some(idx) = args.iter().position(|&e| e == name) {
        args.remove(idx);
        true
    } else {
        false
    }
}

fn eat_arg_with_option<'a>(args: &mut Vec<&'a str>, name: &str) -> Option<&'a str> {
    if let Some(idx) = args.iter().position(|&e| e == name) {
        args.remove(idx);
        if let Some(&opt) = args.get(idx) {
            args.remove(idx);
            Some(opt)
        } else {
            println!("--target parameter missing");
            None
        }
    } else {
        None
    }
}

fn main() {
    let args_owner: Vec<String> = env::args().skip(1).collect();
    let mut args: Vec<&str> = args_owner.iter().map(|s| s.as_str()).collect();

    let target_string = eat_arg_with_option(&mut args, "--target");

    // Dummy for now.
    let want_obj = eat_arg(&mut args, "--obj");

    if args.len() < 2 || args[0] == "--help" {
        println!(
            "Usage:\n  heapgraph find --target TARGET <heapfile>\n  heapgraph gc-census [--obj] <heapfile>"
        );
        return;
    }

    let command = eat_required(&mut args).expect("no command given (see --help)");

    let file_name = *args.first().expect("filename required");
    let file = match File::open(file_name) {
        Ok(f) => f,
        Err(err) => return println!("File error: {}", err),
    };

    if command == "find" {
        let mut target_string = target_string.expect("--target required");

        println!("Parsing file.");
        match CCLog::parse(file) {
            Ok(mut cc_log) => {
                if let Some(addr) = target_string.strip_prefix("0x") {
                    target_string = addr;
                }
                let target = CCLog::atomize_addr(target_string);

                println!("Finding roots.");
                find_roots::find_roots(&mut cc_log, target);
            }
            Err(e) => {
                println!("{}", e);
            }
        }
        return;
    }

    if command == "gc-census" {
        println!("Parsing file.");
        match CCLog::parse(file) {
            Ok(gc_log) => {
                if want_obj {
                    take_obj_census(&gc_log);
                } else {
                    take_census(&gc_log);
                }
                // Fast shutdown.
                io::stdout().flush().unwrap();
                std::process::exit(0);
            }
            Err(e) => {
                println!("{}", e);
            }
        }
    }
}
