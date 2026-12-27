//! DEX 035 layout per https://source.android.com/docs/core/runtime/dex-format .
//! This writer accepts no external opcodes. The only bodies are the matching
//! superclass constructor call and (for services) a fixed library initializer.
use anyhow::{Result, ensure};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, BTreeSet};

const HEADER: usize = 0x70;
const NO_INDEX: u32 = u32::MAX;
const PUBLIC: u32 = 1;
const FINAL: u32 = 0x10;
const NATIVE: u32 = 0x100;
const CONSTRUCTOR: u32 = 0x1_0000;
const STATIC: u32 = 8;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Proto(pub &'static str, pub &'static [&'static str]);

impl Proto {
    fn shorty(self) -> String {
        std::iter::once(self.0)
            .chain(self.1.iter().copied())
            .map(|ty| match ty.as_bytes()[0] {
                b'[' => 'L',
                c => c as char,
            })
            .collect()
    }
}

// The derived order matches DEX method_id: owner, name, then prototype.
// All descriptors and identifiers are ASCII, so UTF-16 ordering agrees.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Method<'a> {
    owner: &'a str,
    name: &'static str,
    proto: Proto,
}

impl<'a> Method<'a> {
    pub(super) fn new(owner: &'a str, name: &'static str, proto: Proto) -> Self {
        Self { owner, name, proto }
    }
}

fn id<T: Ord>(table: &[T], value: &T) -> u16 {
    table.binary_search(value).expect("collected DEX reference") as u16
}

fn sorted<T: Ord>(input: impl IntoIterator<Item = T>) -> Vec<T> {
    BTreeSet::from_iter(input).into_iter().collect()
}

#[derive(Default)]
struct File {
    bytes: Vec<u8>,
    // In physical offset order, including the map itself.
    map: Vec<(u16, u32, u32)>,
}

impl File {
    fn pos(&self) -> u32 {
        self.bytes.len() as u32
    }
    fn align(&mut self) {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
    }
    fn word(&mut self, value: u16) {
        self.bytes.extend(value.to_le_bytes());
    }
    fn dword(&mut self, value: u32) {
        self.bytes.extend(value.to_le_bytes());
    }
    fn put(&mut self, offset: usize, value: u32) {
        self.bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn uleb(&mut self, mut value: u32) {
        while value > 127 {
            self.bytes.push((value as u8 & 127) | 0x80);
            value >>= 7;
        }
        self.bytes.push(value as u8);
    }
    fn section(&mut self, kind: u16, count: usize) {
        if count > 0 {
            self.map.push((kind, count as u32, self.pos()));
        }
    }
    fn table(&mut self, kind: u16, count: usize, stride: usize, header: usize) -> usize {
        let offset = self.bytes.len();
        self.put(header, count as u32);
        self.put(header + 4, self.pos());
        self.section(kind, count);
        self.bytes.resize(offset + count * stride, 0);
        offset
    }
    fn code(&mut self, inputs: u16, insns: &[u16]) -> u32 {
        self.align();
        let offset = self.pos();
        for value in [inputs.max(1), inputs, inputs.max(1), 0] {
            self.word(value);
        }
        self.dword(0);
        self.dword(insns.len() as u32);
        for &unit in insns {
            self.word(unit);
        }
        offset
    }
    fn members(&mut self, items: &[(u16, u32, u32)]) {
        let mut last = 0;
        for &(index, flags, code) in items {
            self.uleb((index - last).into());
            self.uleb(flags);
            self.uleb(code);
            last = index;
        }
    }
    fn finish(mut self, data: u32) -> Vec<u8> {
        self.align();
        self.put(52, self.pos());
        self.section(0x1000, 1);
        self.dword(self.map.len() as u32);
        for (kind, count, offset) in std::mem::take(&mut self.map) {
            self.word(kind);
            self.word(0);
            self.dword(count);
            self.dword(offset);
        }
        self.put(32, self.pos());
        self.put(104, self.pos() - data);
        self.put(108, data);
        // DEX mandates these two format checksums; APK signing is separate.
        let signature = Sha1::digest(&self.bytes[32..]);
        self.bytes[12..32].copy_from_slice(&signature);
        self.put(8, adler2::adler32_slice(&self.bytes[12..]));
        self.bytes
    }
}

pub(super) struct Class<'a> {
    pub owner: &'a str,
    pub parent: &'static str,
    pub arguments: &'static [&'static str],
    pub interfaces: Vec<&'static str>,
    pub callbacks: Vec<Method<'a>>,
}

impl<'a> Class<'a> {
    fn constructor(&self, owner: &'a str) -> Method<'a> {
        Method::new(owner, "<init>", Proto("V", self.arguments))
    }
}

pub(super) fn emit(mut classes: Vec<Class<'_>>, library: Option<&'static str>) -> Result<Vec<u8>> {
    classes.sort_by_key(|c| c.owner);
    ensure!(
        !classes.is_empty() && (library.is_none() || classes.len() == 1),
        "invalid class set"
    );
    let clinit = Method::new(classes[0].owner, "<clinit>", Proto("V", &[]));
    let load = Method::new(
        "Ljava/lang/System;",
        "loadLibrary",
        Proto("V", &["Ljava/lang/String;"]),
    );
    let mut methods = Vec::new();
    for c in &mut classes {
        c.interfaces.sort_unstable();
        c.callbacks.sort_unstable();
        methods.extend([c.constructor(c.owner), c.constructor(c.parent)]);
        methods.extend(c.callbacks.iter().copied());
    }
    if library.is_some() {
        methods.extend([clinit, load]);
    }
    let methods = sorted(methods);
    let protos = sorted(methods.iter().map(|m| m.proto));
    let shorties: Vec<_> = protos.iter().map(|p| p.shorty()).collect();
    let types = sorted(
        methods
            .iter()
            .map(|m| m.owner)
            .chain(classes.iter().flat_map(|c| c.interfaces.iter().copied()))
            .chain(
                protos
                    .iter()
                    .flat_map(|p| std::iter::once(p.0).chain(p.1.iter().copied())),
            ),
    );
    let strings = sorted(
        types
            .iter()
            .copied()
            .chain(methods.iter().map(|m| m.name))
            .chain(shorties.iter().map(String::as_str))
            .chain(library),
    );
    ensure!(
        strings.iter().all(|s| s.is_ascii() && !s.contains('\0'))
            && strings.len() < 65536
            && methods.len() < 65536
            && protos.len() < 65536,
        "unsupported DEX table"
    );

    let mut file = File::default();
    file.section(0, 1);
    file.bytes.resize(HEADER, 0);
    file.bytes[..8].copy_from_slice(b"dex\n035\0");
    file.put(36, HEADER as u32);
    file.put(40, 0x1234_5678);
    let string_ids = file.table(1, strings.len(), 4, 56);
    let type_ids = file.table(2, types.len(), 4, 64);
    let proto_ids = file.table(3, protos.len(), 12, 72);
    let method_ids = file.table(5, methods.len(), 8, 88);
    let class_table = file.table(6, classes.len(), 32, 96);
    let data = file.pos();

    file.section(0x2002, strings.len());
    for (i, s) in strings.iter().enumerate() {
        file.put(string_ids + i * 4, file.pos());
        file.uleb(s.len() as u32);
        file.bytes.extend_from_slice(s.as_bytes());
        file.bytes.push(0);
    }
    for (i, ty) in types.iter().enumerate() {
        file.put(type_ids + i * 4, id(&strings, ty).into());
    }
    let lists = sorted(
        protos
            .iter()
            .map(|p| p.1)
            .chain(classes.iter().map(|c| c.interfaces.as_slice()))
            .filter(|v| !v.is_empty()),
    );
    let mut offsets = BTreeMap::new();
    file.align();
    file.section(0x1001, lists.len());
    for list in lists {
        file.align();
        offsets.insert(list, file.pos());
        file.dword(list.len() as u32);
        for ty in list {
            file.word(id(&types, ty));
        }
    }
    let offset = |list: &[&str]| offsets.get(list).copied().unwrap_or(0);
    for (i, p) in protos.iter().enumerate() {
        let cursor = proto_ids + i * 12;
        file.put(cursor, id(&strings, &shorties[i].as_str()).into());
        file.put(cursor + 4, id(&types, &p.0).into());
        file.put(cursor + 8, offset(p.1));
    }
    for (i, method) in methods.iter().enumerate() {
        let cursor = method_ids + i * 8;
        let key =
            u32::from(id(&types, &method.owner)) | (u32::from(id(&protos, &method.proto)) << 16);
        file.put(cursor, key);
        file.put(cursor + 4, id(&strings, &method.name).into());
    }
    file.align();
    file.section(0x2001, classes.len() + usize::from(library.is_some()));
    let mut constructors = Vec::new();
    for c in &classes {
        // invoke-direct {this, incoming args...}, super.<init>; return-void.
        // All permitted arguments fit one register. No argument transformation.
        let registers = match c.arguments.len() {
            0 => 0,
            1 => 0x10,
            2 => 0x210,
            _ => anyhow::bail!("unsupported constructor"),
        };
        let inputs = 1 + c.arguments.len() as u16;
        let base = id(&methods, &c.constructor(c.parent));
        let code = file.code(inputs, &[(inputs << 12) | 0x70, base, registers, 0x000e]);
        let mut direct = vec![(
            id(&methods, &c.constructor(c.owner)),
            PUBLIC | CONSTRUCTOR,
            code,
        )];
        if let Some(name) = library {
            // const-string v0, name; invoke-static {v0}, System.loadLibrary; return-void
            let code = file.code(
                0,
                &[
                    0x001a,
                    id(&strings, &name),
                    0x1071,
                    id(&methods, &load),
                    0,
                    0x000e,
                ],
            );
            direct.push((id(&methods, &clinit), STATIC | CONSTRUCTOR, code));
            direct.sort_unstable();
        }
        constructors.push(direct);
    }
    file.section(0x2000, classes.len());
    for (i, (c, direct)) in classes.iter().zip(constructors).enumerate() {
        let class = class_table + i * 32;
        file.put(class, id(&types, &c.owner).into());
        file.put(class + 4, PUBLIC | FINAL);
        file.put(class + 8, id(&types, &c.parent).into());
        file.put(class + 12, offset(&c.interfaces));
        file.put(class + 16, NO_INDEX);
        file.put(class + 24, file.pos());
        let virtuals: Vec<_> = c
            .callbacks
            .iter()
            .map(|m| {
                let access = if m.name == "onActivityResult" {
                    4
                } else {
                    PUBLIC
                };
                (id(&methods, m), NATIVE | access, 0)
            })
            .collect();
        file.uleb(0);
        file.uleb(0);
        file.uleb(direct.len() as u32);
        file.uleb(virtuals.len() as u32);
        file.members(&direct);
        file.members(&virtuals);
    }
    Ok(file.finish(data))
}
