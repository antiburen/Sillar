//! El arbol de un origen en memoria: carpetas con sus nombres y, en los archivos, donde esta su
//! contenido.

use sillar_protocol::{FsError, limits};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

/// La carpeta raiz.
pub(crate) const ROOT: u64 = 0;

/// El contenido de un archivo.
#[derive(Debug)]
pub(crate) enum Content {
    /// En memoria (incognito).
    Memory { data: Arc<Vec<u8>>, modified: SystemTime },
    /// En el archivo `number` de la carpeta del origen; el tamano y la fecha son los suyos.
    Disk { number: u64, size: u64, modified: SystemTime, key: crate::sealed::Key },
}

impl Content {
    pub(crate) fn size(&self) -> u64 {
        match self {
            Content::Memory { data, .. } => data.len() as u64,
            Content::Disk { size, .. } => *size,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Kind {
    Dir(BTreeMap<String, u64>),
    File(Content),
}

#[derive(Debug)]
pub(crate) struct Node {
    pub parent: u64,
    pub name: String,
    pub kind: Kind,
}

#[derive(Debug)]
pub(crate) struct Tree {
    nodes: HashMap<u64, Node>,
    next: u64,
}

impl Default for Tree {
    fn default() -> Tree {
        let root = Node { parent: ROOT, name: String::new(), kind: Kind::Dir(BTreeMap::new()) };
        Tree { nodes: HashMap::from([(ROOT, root)]), next: ROOT + 1 }
    }
}

/// Un nombre que puede llevar una entrada: como Chrome, todo menos vacio, `.`, `..` y los
/// separadores, con el tope de largo del protocolo.
pub(crate) fn valid_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && name.len() <= limits::MAX_FILE_NAME && !name.contains(['/', '\\'])
}

impl Tree {
    /// Entradas sin contar la raiz.
    pub(crate) fn entries(&self) -> usize {
        self.nodes.len() - 1
    }

    pub(crate) fn node(&self, id: u64) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub(crate) fn node_mut(&mut self, id: u64) -> Option<&mut Node> {
        self.nodes.get_mut(&id)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&u64, &Node)> {
        self.nodes.iter()
    }

    pub(crate) fn children(&self, dir: u64) -> Option<&BTreeMap<String, u64>> {
        match &self.nodes.get(&dir)?.kind {
            Kind::Dir(c) => Some(c),
            Kind::File(_) => None,
        }
    }

    /// La entrada `name` de la carpeta `dir`.
    pub(crate) fn child(&self, dir: u64, name: &str) -> Option<u64> {
        self.children(dir)?.get(name).copied()
    }

    /// La carpeta de `path` desde la raiz.
    pub(crate) fn dir(&self, path: &[String]) -> Result<u64, FsError> {
        let mut at = ROOT;
        for name in path {
            at = self.child(at, name).ok_or(FsError::NotFound)?;
            if self.children(at).is_none() {
                return Err(FsError::TypeMismatch);
            }
        }
        Ok(at)
    }

    /// La carpeta que contiene lo que nombra `path` y su nombre; `path` no puede ser la raiz.
    pub(crate) fn split<'a>(&self, path: &'a [String]) -> Result<(u64, &'a str), FsError> {
        let (name, dirs) = path.split_last().ok_or(FsError::TypeMismatch)?;
        if !valid_name(name) {
            return Err(FsError::Name);
        }
        Ok((self.dir(dirs)?, name))
    }

    /// El archivo de `path`.
    pub(crate) fn file(&self, path: &[String]) -> Result<u64, FsError> {
        let (dir, name) = self.split(path)?;
        let id = self.child(dir, name).ok_or(FsError::NotFound)?;
        if self.children(id).is_some() {
            return Err(FsError::TypeMismatch);
        }
        Ok(id)
    }

    /// Un numero para una entrada nueva.
    pub(crate) fn number(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }

    /// Pone la entrada `id` (nueva) en `dir`, que ha de ser una carpeta sin otra de ese nombre.
    pub(crate) fn insert(&mut self, id: u64, dir: u64, name: &str, kind: Kind) -> bool {
        if id == ROOT || self.nodes.contains_key(&id) {
            return false;
        }
        let Some(Kind::Dir(children)) = self.nodes.get_mut(&dir).map(|n| &mut n.kind) else { return false };
        if children.contains_key(name) {
            return false;
        }
        children.insert(name.to_string(), id);
        self.next = self.next.max(id.saturating_add(1));
        self.nodes.insert(id, Node { parent: dir, name: name.to_string(), kind });
        true
    }

    /// Quita `id` y lo que tenga debajo; devuelve lo quitado.
    pub(crate) fn remove(&mut self, id: u64) -> Vec<(u64, Node)> {
        let mut gone = Vec::new();
        if id == ROOT {
            return gone;
        }
        if let Some(n) = self.nodes.get(&id) {
            let (parent, name) = (n.parent, n.name.clone());
            if let Some(Kind::Dir(c)) = self.nodes.get_mut(&parent).map(|n| &mut n.kind) {
                c.remove(&name);
            }
        }
        let mut left = vec![id];
        while let Some(id) = left.pop() {
            let Some(node) = self.nodes.remove(&id) else { continue };
            if let Kind::Dir(c) = &node.kind {
                left.extend(c.values());
            }
            gone.push((id, node));
        }
        gone
    }

    /// Mueve `id` a `dir` con el nombre `name`, que esta libre.
    pub(crate) fn relink(&mut self, id: u64, dir: u64, name: &str) {
        let Some(n) = self.nodes.get(&id) else { return };
        let (old_dir, old_name) = (n.parent, n.name.clone());
        if let Some(Kind::Dir(c)) = self.nodes.get_mut(&old_dir).map(|n| &mut n.kind) {
            c.remove(&old_name);
        }
        if let Some(Kind::Dir(c)) = self.nodes.get_mut(&dir).map(|n| &mut n.kind) {
            c.insert(name.to_string(), id);
        }
        if let Some(n) = self.nodes.get_mut(&id) {
            (n.parent, n.name) = (dir, name.to_string());
        }
    }

    /// Niveles desde la raiz hasta `id` (la raiz, 0), o `None` si no llega a ella.
    pub(crate) fn depth(&self, mut id: u64) -> Option<usize> {
        let mut depth = 0;
        while id != ROOT {
            id = self.nodes.get(&id)?.parent;
            depth += 1;
            if depth > limits::MAX_FS_DEPTH {
                return None;
            }
        }
        Some(depth)
    }

    /// Si `id` es `dir` o esta por debajo.
    pub(crate) fn below(&self, mut id: u64, dir: u64) -> bool {
        for _ in 0..=limits::MAX_FS_DEPTH {
            if id == dir {
                return true;
            }
            match self.nodes.get(&id) {
                Some(n) if id != ROOT => id = n.parent,
                _ => return false,
            }
        }
        false
    }
}
