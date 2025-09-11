use std::collections::HashMap;
use std::env;
use std::fs::File;

mod cc_log;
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

fn take_census(log: &CCLog) -> () {
    // Construct a mapping from shape addr => Atom for object "type" description string
    let mut shapes: HashMap<Addr, Addr> = HashMap::new();
    let constructor_path: Vec<Atom> = ["base", "baseshape_proto", "constructor"]
        .iter()
        .map(|&s| log.get_atom_for(s).expect(&format!("should find {}!", s)))
        .collect();

    // Oops. No go.
    let proto_path: Vec<Atom> = ["base", "baseshape_proto"]
        .iter()
        .map(|&s| log.get_atom_for(s).expect(&format!("should find {}!", s)))
        .collect();

    let shape_label = log.get_atom_for("shape").expect("shape atom");

    for (addr, node) in log.nodes.iter() {
        if *addr == Addr(0x1a5e57b6caa0) {
            println!("debug me");
        }
        if node.label == shape_label {
            if let Some(ctor) = js_lookup(log, node, constructor_path.as_slice()) {
                // ctor will be something like the address of a node with label "Function Object" or "Function CType"
                shapes.insert(*addr, ctor);
            } else {
                if let Some(proto) = js_lookup(log, node, proto_path.as_slice()) {
                    shapes.insert(*addr, proto);
                } else {
                    // TODO: Get the clasp->name? Or will that be done for us already?
                }
            }
        }
    }

    let mut counts: HashMap<Atom, u64> = HashMap::new(); // FIXME
    let shape_path = [shape_label];
    for (addr, node) in log.nodes.iter() {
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
        let desc = log.atom_string(atom);
        println!("{} {:?}", count, desc);
    }
}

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
        Ok(gc_log) => {
            take_census(&gc_log);
        }
        Err(e) => {
            println!("{}", e);
        }
    }
}
