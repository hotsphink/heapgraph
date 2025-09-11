use fnv::FnvHasher;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;

pub type Atom = usize;

pub struct StringIntern {
    to_atom: HashMap<String, Atom, BuildHasherDefault<FnvHasher>>,
    from_atom: HashMap<Atom, String, BuildHasherDefault<FnvHasher>>,
}

impl StringIntern {
    pub fn new() -> StringIntern {
        StringIntern {
            to_atom: HashMap::with_hasher(BuildHasherDefault::<FnvHasher>::default()),
            from_atom: HashMap::with_hasher(BuildHasherDefault::<FnvHasher>::default()),
        }
    }

    pub fn add(&mut self, s: &str) -> Atom {
        if let Some(v) = self.to_atom.get(s) {
            return *v;
        }
        let new_id = self.to_atom.len();
        assert_eq!(self.to_atom.insert(String::from(s), new_id), None);
        assert_eq!(self.from_atom.insert(new_id, String::from(s)), None);
        new_id
    }

    pub fn lookup(&self, s: &str) -> Option<Atom> {
        self.to_atom.get(s).copied()
    }

    pub fn get(&self, atom: &Atom) -> &str {
        self.from_atom.get(atom).expect("Didn't find atom")
    }
}
