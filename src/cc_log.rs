use fnv::FnvHasher;
use regex::Regex;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::hash::BuildHasherDefault;
use std::io;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::str::from_utf8;
use std::sync::LazyLock;

use crate::string_intern::{Atom, StringIntern};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Addr(pub u64);

#[derive(Eq, PartialEq)]
pub enum LogType {
    CCLog,
    GCLog,
}

impl fmt::Display for Addr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

pub struct WeakMapEntry {
    /*
        weak_map: Addr,
        key: Addr,
        key_delegate: Addr,
        value: Addr
    */
}

#[derive(PartialEq, Debug)]
pub enum NodeType {
    RefCounted(i32),
    GC(char),
}

#[derive(Debug)]
pub struct EdgeInfo {
    pub addr: Addr,
    pub label: Atom,
}

impl EdgeInfo {
    fn new(addr: Addr, label: Atom) -> EdgeInfo {
        EdgeInfo { addr, label }
    }
}

#[derive(Debug)]
pub struct GraphNode {
    pub node_type: NodeType,
    pub label: Atom,
    // XXX This representation doesn't do anything smart with multiple
    // edges to a single address, but maybe that's better than dealing
    // with a map.
    pub edges: Vec<EdgeInfo>,
}

impl fmt::Display for NodeType {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            NodeType::RefCounted(rc) => write!(f, "rc={}", rc),
            NodeType::GC(color) => write!(
                f,
                "gc[{}]",
                match color {
                    'W' => "white",
                    'B' => "black",
                    'G' => "gray",
                    _ => "unknown",
                }
            ),
        }
    }
}

impl GraphNode {
    pub fn new(node_type: NodeType, label: Atom) -> GraphNode {
        GraphNode {
            node_type,
            label,
            edges: Vec::new(),
        }
    }
}

pub type AddrHashSet = HashSet<Addr, BuildHasherDefault<FnvHasher>>;

pub struct CCLog {
    pub nodes: HashMap<Addr, GraphNode, BuildHasherDefault<FnvHasher>>,
    pub _weak_map_entries: Vec<WeakMapEntry>,
    pub incr_roots: AddrHashSet,
    pub gc_roots: AddrHashSet,
    atoms: StringIntern,
    // XXX Should tracking address formatting (eg win vs Linux).
    pub garbage: AddrHashSet,
    pub known_edges: HashMap<Addr, i32, BuildHasherDefault<FnvHasher>>,
    pub variant: LogType,
}

enum ParsedLine {
    Node(Addr, GraphNode, bool),
    Edge(EdgeInfo),
    WeakMap(Addr, Addr, Addr, Addr),
    IncrRoot(Addr),
    Comment(bool), // Whether this comment starts the "Roots" section.
    Separator,
    Garbage(Addr),
    KnownEdge(Addr, i32),
}

static WEAK_MAP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^WeakMapEntry map=(?:0x)?([:xdigit:]+|\(nil\)) key=(?:0x)?([:xdigit:]+|\(nil\)) keyDelegate=(?:0x)?([:xdigit:]+|\(nil\)) value=(?:0x)?([:xdigit:]+)\r?").unwrap()
});

fn addr_char_val(c: u8) -> u64 {
    match c {
        48..=57 => u64::from(c) - 48,       // digits
        97..=102 => u64::from(c) - 97 + 10, // lower case a-f
        _ => panic!("invalid character {}", c as char),
    }
}

fn read_addr_val(s: &[u8]) -> (u64, usize) {
    let mut addr = 0;
    let mut chars_read = 0;
    for c in s {
        if *c == b' ' {
            break;
        }
        addr *= 16;
        addr += addr_char_val(*c);
        chars_read += 1;
    }
    (addr, chars_read)
}

fn refcount_char_val(c: u8) -> Option<i32> {
    match c {
        48..=57 => Some(i32::from(c) - 48), // digits
        _ => None,
    }
}

fn read_refcount_val(s: &[u8]) -> (i32, usize) {
    let mut len = 1;
    let mut rc = refcount_char_val(s[0]).unwrap();
    while let Some(v) = refcount_char_val(s[len]) {
        rc *= 10;
        rc += v;
        len += 1;
    }
    (rc, len)
}

fn expect_bytes(expected: &[u8], s: &[u8]) -> Result<(), ParseError> {
    for (x, y) in expected.iter().zip(s) {
        if *x as char != *y as char {
            return Err(ParseError::new(
                format!(
                    "Unexpected character: got '{}', expected '{:?}'",
                    *y as char,
                    String::from_utf8_lossy(expected)
                )
                .as_str(),
            ));
        }
    }
    Ok(())
}

enum ParseChunk<'a> {
    FixedString(&'a [u8]),
    Address,
    RefCount,
    OptionalString(&'a [u8]),
}

#[derive(Debug)]
pub struct ParseError {
    message: String,
    source: Option<Box<ParseError>>,
}

impl ParseError {
    pub fn new(message: &str) -> ParseError {
        Self {
            message: message.to_string(),
            source: None,
        }
    }

    pub fn with_source(message: &str, source: ParseError) -> Self {
        Self {
            message: message.to_string(),
            source: Some(Box::new(source)),
        }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(source) = &self.source {
            write!(f, "{}, due to\n{}", self.message, source)
        } else {
            write!(f, "{}", self.message)
        }
    }
}

impl std::error::Error for ParseError {}

impl From<&'static str> for ParseError {
    fn from(msg: &'static str) -> Self {
        ParseError::new(msg)
    }
}

impl From<String> for ParseError {
    fn from(msg: String) -> Self {
        ParseError {
            message: msg,
            source: None,
        }
    }
}

fn split_addr(mut s: &[u8]) -> Result<(Addr, usize), ParseError> {
    expect_bytes(b"0x", s)?;
    s = &s[2..];
    let (new_addr, addr_len) = read_addr_val(s);
    Ok((Addr(new_addr), 2 + addr_len))
}

fn skip_expected<'s>(s: &'s [u8], expected: &[u8]) -> Result<&'s [u8], ParseError> {
    expect_bytes(expected, s)?;
    Ok(&s[expected.len()..])
}

fn process_string_with_refcount(
    atoms: &mut StringIntern,
    chunks: &[ParseChunk],
    mut s: &[u8],
) -> Result<(Option<Addr>, Atom, Option<i32>), ParseError> {
    let mut addr = None;
    let mut rc = None;
    for e in chunks {
        match *e {
            ParseChunk::FixedString(expected) => {
                s = skip_expected(s, expected)?;
            }
            ParseChunk::OptionalString(expected) => {
                if let Some(rest) = s.strip_prefix(expected) {
                    s = rest;
                }
            }
            ParseChunk::Address => {
                if addr.is_some() {
                    return Err("Only expected one address in ParseChunk list".into());
                }
                assert!(addr.is_none(),);
                let (new_addr, addr_len) = split_addr(s).unwrap();
                addr = Some(new_addr);
                s = &s[addr_len..];
            }
            ParseChunk::RefCount => {
                let (rc_val, rc_len) = read_refcount_val(s);
                if rc.is_some() {
                    return Err("Only expected one refcount in ParseChunk list".into());
                }
                rc = Some(rc_val);
                s = &s[rc_len..];
            }
        }
    }

    Ok((addr, atoms.add(from_utf8(s).unwrap()), rc))
}

fn process_string(
    atoms: &mut StringIntern,
    chunks: &[ParseChunk],
    s: &[u8],
) -> Result<(Addr, Atom), ParseError> {
    let (addr, lbl, rc) = process_string_with_refcount(atoms, chunks, s)?;
    assert!(rc.is_none());
    Ok((addr.unwrap(), lbl))
}

fn process_string_fixed(
    atoms: &mut StringIntern,
    fixed_string: &[u8],
    s: &[u8],
) -> Result<Atom, ParseError> {
    let chunks = [ParseChunk::FixedString(fixed_string)];
    let (addr, lbl, rc) = process_string_with_refcount(atoms, &chunks, s)?;
    assert!(addr.is_none());
    assert!(rc.is_none());
    Ok(lbl)
}

impl CCLog {
    fn new() -> CCLog {
        CCLog {
            nodes: HashMap::with_hasher(BuildHasherDefault::<FnvHasher>::default()),
            _weak_map_entries: Vec::new(),
            incr_roots: HashSet::with_hasher(BuildHasherDefault::<FnvHasher>::default()),
            gc_roots: HashSet::with_hasher(BuildHasherDefault::<FnvHasher>::default()),
            atoms: StringIntern::new(),
            garbage: HashSet::with_hasher(BuildHasherDefault::<FnvHasher>::default()),
            known_edges: HashMap::with_hasher(BuildHasherDefault::<FnvHasher>::default()),
            variant: LogType::CCLog,
        }
    }

    pub fn atomize_addr(addr_str: &str) -> Addr {
        match u64::from_str_radix(addr_str, 16) {
            Ok(v) => Addr(v),
            Err(e) => {
                println!("Invalid address string: '{}' ({:?})", addr_str, e);
                panic!("Invalid address string")
            }
        }
    }

    pub fn atomize_label(&mut self, label: &str) -> Atom {
        self.atoms.add(label)
    }

    pub fn get_atom_for(&self, label: &str) -> Option<Atom> {
        self.atoms.lookup(label)
    }

    pub fn atom_string(&self, a: &Atom) -> String {
        String::from(self.atoms.get(a))
    }

    pub fn node_label(&self, node: &Addr) -> Option<String> {
        self.nodes.get(node).map(|g| self.atom_string(&g.label))
    }

    fn add_node(&mut self, curr_node: Option<(Addr, GraphNode)>) -> Result<(), ParseError> {
        if let Some((addr, mut node)) = curr_node {
            node.edges.shrink_to_fit();
            if self.nodes.insert(addr, node).is_none() {
                Ok(())
            } else {
                //Err(ParseError::new("duplicate address"))
                //println!("duplicate! {:08x}", addr);
                // Could check whether the descriptor is the same?
                Ok(())
            }
        } else {
            Ok(()) // ???
        }
    }

    fn atomize_weakmap_addr(x: &str) -> Addr {
        CCLog::atomize_addr(if x == "(nil)" { "0" } else { x })
    }

    fn parse_addr_line(
        atoms: &mut StringIntern,
        addr: Addr,
        s: &[u8],
        in_roots: bool,
    ) -> Result<Option<ParsedLine>, ParseError> {
        match s[2] as char {
            'g' => {
                if s[3] == b'c' {
                    // [gc] or [gc.marked]
                    if s[4] == b']' {
                        let label = process_string_fixed(atoms, b" [gc] ", s)?;
                        return Ok(Some(ParsedLine::Node(
                            addr,
                            GraphNode::new(NodeType::GC('W'), label),
                            false,
                        )));
                    } else {
                        let label = process_string_fixed(atoms, b" [gc.marked] ", s)?;
                        // FIXME
                        return Ok(Some(ParsedLine::Node(
                            addr,
                            GraphNode::new(NodeType::GC('B'), label),
                            false,
                        )));
                    }
                }
                expect_bytes(b" [garbage]", s)?;
                Ok(Some(ParsedLine::Garbage(addr)))
            }
            'r' => {
                // [rc=1234]
                let ps = [
                    ParseChunk::FixedString(b" [rc="),
                    ParseChunk::RefCount,
                    ParseChunk::FixedString(b"] "),
                ];
                if let (None, label, Some(rc)) = process_string_with_refcount(atoms, &ps, s)? {
                    Ok(Some(ParsedLine::Node(
                        addr,
                        GraphNode::new(NodeType::RefCounted(rc), label),
                        false,
                    )))
                } else {
                    Ok(None)
                }
            }
            ' ' => {
                match s[1] {
                    b'B' | b'G' | b'W' => {
                        // 0xaddr B some GC thing
                        let color = s[1] as char;
                        let expect = [b' ', s[1], b' '];
                        let label = process_string_fixed(atoms, &expect, s)?;
                        Ok(Some(ParsedLine::Node(
                            addr,
                            GraphNode::new(NodeType::GC(color), label),
                            in_roots,
                        )))
                    }
                    _ => Err(ParseError::new(&format!(
                        "Invalid color char '{}' after space",
                        s[1] as char
                    ))),
                }
            }
            _ => {
                let ps = [
                    ParseChunk::FixedString(b" [known="),
                    ParseChunk::RefCount,
                    ParseChunk::FixedString(b"]"),
                ];
                match process_string_with_refcount(atoms, &ps, s) {
                    Ok((None, _, Some(count))) => {
                        // XXX Comments say that 0x0 is in the
                        // results sometimes. Is this still true?
                        Ok(Some(ParsedLine::KnownEdge(addr, count)))
                    }
                    Ok(_) => Ok(None),
                    Err(e) => Err(ParseError::with_source("Wanted string with refcount", e)),
                }
            }
        }
    }

    fn parse_line(
        atoms: &mut StringIntern,
        line: &str,
        in_roots: bool,
    ) -> Result<ParsedLine, ParseError> {
        let s = line.as_bytes();
        match s[0] as char {
            '>' => {
                let ps = [
                    ParseChunk::FixedString(b"> "),
                    ParseChunk::Address,
                    ParseChunk::FixedString(b" "),
                    ParseChunk::OptionalString(b"B "),
                    ParseChunk::OptionalString(b"G "),
                    ParseChunk::OptionalString(b"W "),
                ];
                let (addr, label) = process_string(atoms, &ps, s)?;
                Ok(ParsedLine::Edge(EdgeInfo::new(addr, label)))
            }
            '#' => Ok(ParsedLine::Comment(line.contains("# Roots."))),
            'W' => {
                if let Some(caps) = WEAK_MAP_RE.captures(line) {
                    let map = CCLog::atomize_weakmap_addr(caps.get(1).unwrap().as_str());
                    let key = CCLog::atomize_weakmap_addr(caps.get(2).unwrap().as_str());
                    let delegate = CCLog::atomize_weakmap_addr(caps.get(3).unwrap().as_str());
                    let val = CCLog::atomize_weakmap_addr(caps.get(4).unwrap().as_str());
                    Ok(ParsedLine::WeakMap(map, key, delegate, val))
                } else {
                    panic!("Invalid line starting with W: {}", line)
                }
            }
            'I' => {
                let ps = [
                    ParseChunk::FixedString(b"IncrementalRoot "),
                    ParseChunk::Address,
                ];
                let (addr, _) = process_string(atoms, &ps, s)?;
                Ok(ParsedLine::IncrRoot(addr))
            }
            '=' => {
                expect_bytes(b"==========", s)?;
                Ok(ParsedLine::Separator)
            }
            _ => {
                // All of the remaining cases start with an address.
                let (addr, addr_len) = split_addr(s)?;
                let rest = &s[addr_len..];
                if let Some(pl) = CCLog::parse_addr_line(atoms, addr, rest, in_roots)? {
                    Ok(pl)
                } else {
                    Err(format!("Expected address in line {}", line).into())
                }
            }
        }
    }

    pub fn parse(f: File) -> Result<CCLog, ParseError> {
        let reader = BufReader::new(f);
        let mut cc_graph = CCLog::new();
        let mut curr_node = None;

        let mut atoms = StringIntern::new();

        let mut in_roots = false;
        for (lineno, res) in reader.lines().enumerate() {
            if lineno > 0 && lineno % 1000000 == 0 {
                eprint!("\rprocessed {} lines...", lineno);
                let _ = io::stdout().flush();
            }
            let line = res.unwrap();
            let parsed = CCLog::parse_line(&mut atoms, &line, in_roots);
            if let Err(e) = parsed {
                return Err(ParseError::with_source(
                    &format!("parse error at line {}", lineno),
                    e,
                ));
            }
            let pl = parsed.unwrap();
            match pl {
                ParsedLine::Node(addr, n, is_gc_root) => {
                    if let Err(e) = cc_graph.add_node(curr_node) {
                        return Err(ParseError::with_source(
                            &format!("error at line {}: '{}'", lineno, line),
                            e,
                        ));
                    }
                    curr_node = Some((addr, n));
                    if is_gc_root {
                        cc_graph.gc_roots.insert(addr);
                    }
                }
                ParsedLine::Edge(e) => curr_node.as_mut().unwrap().1.edges.push(e),
                ParsedLine::WeakMap(_map, _key, _delegate, _value) => {}
                ParsedLine::IncrRoot(addr) => {
                    cc_graph.incr_roots.insert(addr);
                }
                ParsedLine::Comment(starts_roots) => {
                    in_roots = starts_roots;
                }
                ParsedLine::Separator => {
                    cc_graph.add_node(curr_node)?;
                    curr_node = None;
                }
                ParsedLine::Garbage(obj) => assert!(cc_graph.garbage.insert(obj)),
                ParsedLine::KnownEdge(obj, rc) => {
                    assert!(cc_graph.known_edges.insert(obj, rc).is_none())
                }
            }
        }
        eprintln!();

        // Add the final node.
        if curr_node.is_some()
            && let Err(e) = cc_graph.add_node(curr_node)
        {
            return Err(ParseError::with_source("error at last line", e));
        }

        // Kind of a hack, but good enough.
        cc_graph.variant = if cc_graph.gc_roots.is_empty() {
            LogType::CCLog
        } else {
            LogType::GCLog
        };

        cc_graph.atoms = atoms;
        Ok(cc_graph)
    }
}
