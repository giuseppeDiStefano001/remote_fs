use std::collections::HashMap;

pub const ROOT_INO: u64 = 1;

pub struct InodeTable{
    by_ino: HashMap<u64, String>,
    by_path: HashMap<String, u64>,
    next: u64,
}

impl InodeTable{

    pub fn new() -> Self{
        let mut t = Self{
            by_ino: HashMap::new(),
            by_path: HashMap::new(),
            next: ROOT_INO +1 ,
        };
        t.by_ino.insert(ROOT_INO, String::new());
        t.by_path.insert(String::new(), ROOT_INO);
        t
    }

    pub fn path(&self, ino: u64) -> Option<&str>{
        self.by_ino.get(&ino).map(|s| s.as_str())
    }

    pub fn ino(&mut self, path: String) -> u64{
        if let Some(&ino) = self.by_path.get(&path){
            return ino
        }
        let ino = self.next;
        self.next += 1;
        self.by_ino.insert(ino, path.to_string());
        self.by_path.insert(path.to_string(), ino);
        ino
    }

    pub fn remove_path(&mut self, path: &str) {
        if path.is_empty() {
            return;
        }
        let under = format!("{path}/");
        let gone : Vec<(String, u64)> = self
            .by_path
            .iter()
            .filter(|(p, _)|p.as_str() == path || p.starts_with(&under))
            .map(|(p, i)| (p.clone(), *i))
            .collect();
        for (path, ino) in gone {
            self.by_path.remove(&path);
            self.by_ino.remove(&ino);
        }
    }

    pub fn rename_path(&mut self, old_path: &str, new_path: &str){
        self.remove_path(new_path);
        let under = format!("{old_path}/");
        let moved: Vec<(String, u64)> = self.by_path
            .iter()
            .filter(|(p, _)| p.as_str() == old_path || p.starts_with(&under))
            .map(|(p, i)| (p.clone(), *i))
            .collect();
        for (p, ino) in moved {
            self.by_path.remove(&p);
            let np = format!("{new_path}{}", &p[old_path.len()..]);
            self.by_ino.insert(ino, np.clone());
            self.by_path.insert(np, ino);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn root_exists(){
        let t = InodeTable::new();
        assert_eq!(t.path(ROOT_INO), Some(""));
    }

    #[test] fn same_path_same_inode() {
        let mut t = InodeTable::new();
        let a = t.ino("docs/note.txt".to_string());
        let b = t.ino("docs/note.txt".to_string());
        assert_eq!(a, b);
        assert_eq!(t.path(a), Some("docs/note.txt"));
        assert_ne!(a, ROOT_INO);
    }


}