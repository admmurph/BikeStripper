//! BikeStripper: "No Mirrors" and "No Plate" options in the mod shops: No Mirrors
//! for every bike with a mirrors option, No Plate for those with a plate position option.
//!
//! The game builds a vehicle's mod-shop options from its kit: a list of parts,
//! each sold as an item from the item database. This mod adds two parts that
//! fit nothing and instead hide bones of the stock bike (the mirrors; the plate,
//! its holder, plate light, reflector and rear indicators), and sells them
//! through two cut, unused item entries (stitching colours nobody can buy).
//! It gives those items a name, the right shop camera and a price (BikeStripper.ini).
//!
//! Only data is changed, never the game's code, and nothing is written to saves
//! but the item a bike has fitted. Without this mod that item names no part, so
//! the bike shows its stock mirrors and plate again and can still be changed in a
//! shop: removing the mod is safe.

#![allow(non_snake_case)] // the DLL's name, BikeStripper

use std::collections::HashSet;
use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const LOG_FILE: &str = "BikeStripper.log";
const OPTIONS_FILE: &str = "BikeStripper.ini";
const LOG_LINES_MAX: usize = 2000;
const PRICE_MAX: i64 = 10_000_000;
const PRICE_DEFAULT: u32 = 15;

// Where things are in game_scarlett_master.exe 1.0.2.1 (RVAs).
/// Pointer to the part catalog: {cap u32 +0x10, count u32 +0x14, offsets +0x18}.
const PART_CATALOG: usize = 0xab8_3eb8;
/// Base the catalog offsets count from (u32 offsets, so parts sit within 4 GB of it).
const DATA_BASE: usize = 0xab8_3ec0;
/// Pointer to the vehicle kit catalog (same layout).
const KIT_CATALOG: usize = 0xa92_2f20;
/// Pointer to the item database.
const ITEM_DB: usize = 0xabb_75a0;
/// Pointer to the item cost table.
const COST_TABLE: usize = 0xabb_9aa8;
/// vtables: a text map resource, a part piece reference, a bone-hide list, a part.
const TEXT_MAP_VTABLE: usize = 0x620_9118;
const PIECE_REF_VTABLE: usize = 0x63e_1fe0;
const BONE_LIST_VTABLE: usize = 0x63e_14a0;
const PART_VTABLE: usize = 0x63e_2310;

/// The game's code that uses the layouts above, as this mod knows it.
const CHECKS: [(usize, &str); 3] = [
    // Part lookup in the catalog: sorted flags +0x20/+0x21, count +0x14, offsets +0x18 from DATA_BASE, hash at +0x20.
    (0x4_98b3, "4c8b05f6e851084d85c074568b481085c9744f4180782001750b41807821010f85c7000000418b50144885d274344d8b40184c8b0dd4a5b30a48c1e2024531d2478b1c104b8d04194d85db4c0f45d841394b200f84e40000004983c2044c39d275de"),
    // Item lookup: entries +0x58, count +0x60, 0x68 bytes each.
    (0xb1_edac, "0fb74f604885c97443488b57584989c94989c84889d049d1e84d6bd06842393410730b49f7d04a8d4410684d01c84d89c14d85c07fe0486bc9684801ca4839d0740a393075"),
    // Acquire cost: cost table records +0x30 / count +0x38, 0x28 bytes each.
    (0x3e9_f175, "4c8b252ca9d1064d85e40f84c9000000e886f7a9fc84c0740f89f9e83ba649ff84c00f85b1000000410fb74424384885c00f84a2000000498b4c24304889c24989cc4989d049d1e84f8d0c804d89c249f7d24f8d4ccc284901d2413979d84d0f43d04d0f42e14c89d24d85d27fd4488d0480488d04c14939c4745e41393c247558"),
];

/// Item database entry: type, part, class pointer and class hash (the class picks the shop camera).
const DB_ENTRIES: usize = 0x58;
const DB_COUNT: usize = 0x60;
const DB_ENTRY_SIZE: usize = 0x68;
const DB_CLASS: usize = 0x08;
const DB_CLASS_HASH: usize = 0x14;
const DB_TYPE: usize = 0x18;
const DB_PART: usize = 0x30;
/// Item attribute table in the item database object: records {key, .., attrs +0x10, count u16 +0x18}.
const DB_ATTRS: usize = 0x110;
const DB_ATTRS_COUNT: usize = 0x118;
/// joaat of the item type of vehicle mods.
const ITEM_TYPE_VEHICLE_MOD: u32 = 0x7a5e_4819;
/// Attribute fields: the name and the short name (u32 text keys).
const ATTR_NAME: u32 = 0x7318_6832;
const ATTR_SHORT_NAME: u32 = 0x1e32_a1bb;
/// Cost entry type holding the {currency, amount} list.
const COST_PRICE: u32 = 0xc96f_ec6b;
/// Text key of "Sport Mirrors": marks the text map that has the shop's part names.
const TEXT_SPORT_MIRRORS: u32 = 0x6673_2eef;

/// Mod slots.
const SLOT_MIRRORS: u32 = 0x170c_3d78;
const SLOT_PLATE: u32 = 0xefb5_69f5; // joaat("plate_position")
/// Piece giving the mirror slot its shop camera group (MIRRORS).
const PIECE_MIRRORS_GROUP: u32 = 0xd748_3f76;
/// A part whose first piece is a bone-hide list: the template for ours.
const BONE_LIST_TEMPLATE: u32 = 0x9420_5cf2;
const TRAIT_GROUP: u32 = 1;
const TRAIT_BONE_HIDE: u32 = 0x37;

struct Option_ {
    what: &'static str,
    part: &'static str,
    label: &'static str,
    text: &'static str,
    /// The cut item taken over (VEHICLEMOD_CMN_RESPRAY_INT_STITCHING_COLOUR_*).
    item: u32,
    /// A stock part of the same slot to copy: the Alvino V1's own.
    source: u32,
    slot: u32,
    group: bool,
    bones: &'static [u32],
    /// The bike kits that get this option.
    kits: &'static [u32],
}

/// Every bike kit (game 1.0.2.1) with a plate position option: Manchez, Esskey, Alvino V1,
/// Nightblade, Sanchez, SFB 1000, Lectro, Cliffhanger, Avarus, Zombie, Carbon RS, Double T.
const PLATE_KITS: [u32; 12] = [
    0x5e04_9b33, 0x6273_c722, 0x67f5_899e, 0x687f_b2cc, 0x6b06_d49f, 0x6daf_a7f1, 0x8d4b_30d5, 0xa432_9ef5, 0xa551_afd8, 0xbee6_131d, 0xc715_40cc, 0xf8b0_521b,
];
/// Every bike kit with a mirrors option: the twelve above, then Aphid, Blazer 4, Enduro,
/// FCR, Nimbe, Ragno and Sovereign 107 (no plate position option on these).
const MIRROR_KITS: [u32; 19] = [
    0x5e04_9b33, 0x6273_c722, 0x67f5_899e, 0x687f_b2cc, 0x6b06_d49f, 0x6daf_a7f1, 0x8d4b_30d5, 0xa432_9ef5, 0xa551_afd8, 0xbee6_131d, 0xc715_40cc, 0xf8b0_521b,
    0xdb36_f0f9, 0x0312_7ce8, 0xa5e5_bbfd, 0x577f_fc27, 0x0256_572f, 0xa67c_febe, 0x6c8c_f20d,
];

const OPTIONS: [Option_; 2] = [
    Option_ {
        what: "No Mirrors",
        part: "bikemod_no_mirrors",
        label: "BIKEMOD_NO_MIRRORS_NAME",
        text: "No Mirrors",
        item: 0xf38a_31c5,
        source: 0xa812_f005,
        slot: SLOT_MIRRORS,
        group: true,
        // mirror_l, mirror_r, mirror_l_glass, mirror_r_glass, mirror_base_l, mirror_base_r
        bones: &[0x5a32_3121, 0x70e8_de62, 0xa089_e1f7, 0x8a4a_e813, 0xa503_395d, 0x3e2c_6bad],
        kits: &MIRROR_KITS,
    },
    Option_ {
        what: "No Plate",
        part: "bikemod_no_plate",
        label: "BIKEMOD_NO_PLATE_NAME",
        text: "No Plate",
        item: 0x4120_ec2c,
        source: 0x3354_be97,
        slot: SLOT_PLATE,
        group: false,
        // Every bone the bikes' own plate options hide but the tail lights: plate_r, platelight,
        // platelight_glass, tail_tidy, reflectors_r, the rear indicators and their glass, holders.
        bones: &[
            0xed2a_cc8f, 0x3dcd_a6a2, 0x06b8_4fd2, 0xa931_529a, 0xc2a3_b491, 0x8350_eeb2, 0x7e8e_e2c7, 0x567b_0a43, 0x51e7_33c9, 0xdcd8_05b7,
            0xea72_bd6c, 0xab32_d2cc, 0xfee6_4edd, 0xc2cf_161e, 0x40a7_3b88, 0xb0fe_fe56, 0x7f18_bffd, 0x4919_27cf, 0x7c22_79ba,
        ],
        kits: &PLATE_KITS,
    },
];

// ---------------------------------------------------------------- Windows

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MemoryInfo {
    base: usize,
    allocation_base: usize,
    allocation_protect: u32,
    partition: u32,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
    unused: u32,
}

#[repr(C)]
#[derive(Default)]
struct SystemTimeParts {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_IMAGE: u32 = 0x100_0000;
const PAGE_READWRITE: u32 = 0x04;
const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
    fn FileTimeToSystemTime(file_time: *const u64, system_time: *mut SystemTimeParts) -> i32;
    fn SystemTimeToTzSpecificLocalTime(zone: *const c_void, utc: *const SystemTimeParts, local: *mut SystemTimeParts) -> i32;
    fn VirtualQuery(address: *const c_void, info: *mut MemoryInfo, length: usize) -> usize;
    fn VirtualAlloc(address: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    fn GetCurrentProcess() -> *mut c_void;
    fn GetCurrentThread() -> *mut c_void;
    fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    fn ReadProcessMemory(process: *mut c_void, address: *const c_void, buffer: *mut c_void, size: usize, read: *mut usize) -> i32;
    fn WriteProcessMemory(process: *mut c_void, address: *mut c_void, buffer: *const c_void, size: usize, written: *mut usize) -> i32;
}

const DLL_PROCESS_ATTACH: u32 = 1;

/// Starts the mod's thread and returns at once: nothing is done under the
/// loader lock, and a failure here never stops the game from starting.
#[unsafe(no_mangle)]
pub extern "system" fn DllMain(module: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        let module = module as usize;
        let _ = std::thread::Builder::new().name("BikeStripper".to_owned()).spawn(move || {
            let _ = std::panic::catch_unwind(|| run(module));
        });
    }
    1
}

/// The game's name hash (Jenkins one-at-a-time, lower case).
fn joaat(text: &str) -> u32 {
    let mut h: u32 = 0;
    for c in text.bytes() {
        h = h.wrapping_add(c.to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

// ---------------------------------------------------------------- memory

/// Reads this process's own memory without a fault if it is not there.
fn read(address: usize, buffer: &mut [u8]) -> bool {
    if address < 0x1_0000 {
        return false;
    }
    let mut got = 0usize;
    // SAFETY: our own buffer and its length; the call fails cleanly on memory that cannot be read.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), address as *const c_void, buffer.as_mut_ptr().cast(), buffer.len(), &mut got) };
    ok != 0 && got == buffer.len()
}

/// Writes this process's own memory; fails cleanly where it is gone. Aligned
/// writes of up to 8 bytes are seen whole by the game's threads.
fn write(address: usize, bytes: &[u8]) -> bool {
    if address < 0x1_0000 {
        return false;
    }
    let mut put = 0usize;
    // SAFETY: our own buffer; the call fails cleanly on memory that cannot be written.
    let ok = unsafe { WriteProcessMemory(GetCurrentProcess(), address as *mut c_void, bytes.as_ptr().cast(), bytes.len(), &mut put) };
    ok != 0 && put == bytes.len()
}

fn bytes(address: usize, n: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; n];
    read(address, &mut b).then_some(b)
}
fn u16_at(address: usize) -> Option<u16> {
    let mut b = [0u8; 2];
    read(address, &mut b).then(|| u16::from_le_bytes(b))
}
fn u32_at(address: usize) -> Option<u32> {
    let mut b = [0u8; 4];
    read(address, &mut b).then(|| u32::from_le_bytes(b))
}
fn u64_at(address: usize) -> Option<usize> {
    let mut b = [0u8; 8];
    read(address, &mut b).then(|| u64::from_le_bytes(b) as usize)
}
fn put32(address: usize, v: u32) -> bool {
    write(address, &v.to_le_bytes())
}
fn put64(address: usize, v: usize) -> bool {
    write(address, &(v as u64).to_le_bytes())
}
fn set32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn set64(b: &mut [u8], at: usize, v: usize) {
    b[at..at + 8].copy_from_slice(&(v as u64).to_le_bytes());
}

/// Whether `[address, address + len)` is committed, plainly writable memory, so
/// it can be written directly (WriteProcessMemory costs ~1.6 ms a call on the
/// game's memory: 11,000 single writes took 18 s).
fn plainly_writable(address: usize, len: usize) -> bool {
    let end = address + len;
    let mut at = address;
    while at < end {
        let Some(info) = query(at) else { return false };
        if info.state != MEM_COMMIT || info.protect != PAGE_READWRITE {
            return false;
        }
        at = info.base + info.size;
    }
    true
}

/// Stores u32s one by one, each whole (aligned atomic stores), in the given order.
/// Only for memory `plainly_writable` has checked.
fn store_u32s(writes: impl Iterator<Item = (usize, u32)>) {
    use std::sync::atomic::{AtomicU32, Ordering};
    for (address, value) in writes {
        debug_assert!(address % 4 == 0);
        // SAFETY: the caller checked the range is committed read-write memory; aligned u32 slots.
        unsafe { (*(address as *const AtomicU32)).store(value, Ordering::SeqCst) };
    }
}

fn query(address: usize) -> Option<MemoryInfo> {
    let mut info = MemoryInfo::default();
    // SAFETY: our own struct and its size.
    let n = unsafe { VirtualQuery(address as *const c_void, &mut info, size_of::<MemoryInfo>()) };
    (n != 0 && info.size != 0).then_some(info)
}

/// Memory of our own that is never freed: the game keeps pointers into it.
struct Arena {
    next: usize,
    end: usize,
}

impl Arena {
    fn new(size: usize) -> Option<Arena> {
        // SAFETY: a fresh allocation of our own.
        let base = unsafe { VirtualAlloc(std::ptr::null_mut(), size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as usize;
        (base != 0).then_some(Arena { next: base, end: base + size })
    }
    fn take(&mut self, size: usize) -> Option<usize> {
        let at = (self.next + 15) & !15;
        (at + size <= self.end).then(|| {
            self.next = at + size;
            at
        })
    }
    fn put(&mut self, data: &[u8]) -> Option<usize> {
        let at = self.take(data.len().max(1))?;
        write(at, data).then_some(at)
    }
}

fn words32(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn words64(values: &[usize]) -> Vec<u8> {
    values.iter().flat_map(|v| (*v as u64).to_le_bytes()).collect()
}

fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap_or(0)).collect()
}

fn code_matches(base: usize) -> bool {
    CHECKS.iter().all(|(rva, code)| {
        let want = hex_bytes(code);
        bytes(base + rva, want.len()).is_some_and(|got| got == want)
    })
}

/// Where the game's code is loaded, once it is there and is the version this mod knows.
fn find_game() -> Option<usize> {
    let mut images: Vec<(usize, usize)> = Vec::new();
    let mut address = 0x1_0000usize;
    while address < 0x7fff_ffff_0000 {
        let Some(info) = query(address) else { break };
        if info.state == MEM_COMMIT && info.kind == MEM_IMAGE {
            let end = info.base + info.size;
            match images.last_mut() {
                Some(last) if last.0 == info.allocation_base => last.1 = end,
                _ => images.push((info.allocation_base, end)),
            }
        }
        address = info.base.saturating_add(info.size);
    }
    images.into_iter().filter(|(base, end)| end - base > COST_TABLE).map(|(base, _)| base).find(|base| code_matches(*base))
}

// ---------------------------------------------------------------- the game's tables

/// Binary search of `count` sorted records of `size` bytes with a u32 key at their start.
fn find_record(records: usize, count: usize, size: usize, key: u32) -> Option<usize> {
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if u32_at(records + mid * size)? < key {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    (lo < count && u32_at(records + lo * size)? == key).then_some(records + lo * size)
}

/// A catalog of parts or kits: entries are u32 offsets from the data base, the hash at +0x20.
#[derive(Clone, Copy)]
struct Catalog {
    header: usize,
    data: usize,
}

impl Catalog {
    fn count(&self) -> usize {
        u32_at(self.header + 0x14).unwrap_or(0) as usize
    }
    fn offsets(&self) -> usize {
        u64_at(self.header + 0x18).unwrap_or(0)
    }
    /// The game looks parts up by binary search when byte +0x20 is 1 and byte +0x21 is
    /// not, else by a linear scan. The array is kept sorted either way.
    fn binary(&self) -> bool {
        bytes(self.header + 0x20, 2).is_some_and(|b| b[0] == 1 && b[1] != 1)
    }
    fn entry(&self, i: usize) -> Option<usize> {
        let off = u32_at(self.offsets() + 4 * i)? as usize;
        (off != 0).then_some(self.data + off)
    }
    fn hash(&self, i: usize) -> Option<u32> {
        u32_at(self.entry(i)? + 0x20)
    }
    fn all(&self) -> Vec<usize> {
        let n = self.count();
        let Some(raw) = bytes(self.offsets(), 4 * n) else { return Vec::new() };
        raw.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap()) as usize).filter(|o| *o != 0).map(|o| self.data + o).collect()
    }
    /// The offsets, in one read.
    fn offset_list(&self) -> Option<Vec<u32>> {
        let n = self.count();
        bytes(self.offsets(), 4 * n).map(|raw| raw.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
    }
    /// Whether the hashes are in ascending order (checked on a sample: the game's own catalog always is).
    fn looks_sorted(&self) -> bool {
        let n = self.count();
        let step = (n / 512).max(1);
        let sample: Vec<u32> = (0..n).step_by(step).filter_map(|i| self.hash(i)).collect();
        sample.windows(2).all(|w| w[0] < w[1])
    }
    /// Sorted index where `hash` is or would go.
    fn position(&self, hash: u32) -> Option<usize> {
        let n = self.count();
        let (mut lo, mut hi) = (0usize, n);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.hash(mid)? < hash {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Some(lo)
    }
    /// The part as the game finds it. The catalog is sorted (the game's own data and
    /// every insert of this mod keep it so), so a binary search finds what a linear
    /// scan would, in ~16 reads instead of 52,000.
    fn find(&self, hash: u32) -> Option<usize> {
        let i = self.position(hash)?;
        (i < self.count() && self.hash(i)? == hash).then(|| self.entry(i)).flatten()
    }
    /// Takes `entry` out wherever it is (a copy at the wrong place is never found).
    fn remove(&self, entry: usize) -> bool {
        let n = self.count();
        let offs = self.offsets();
        let Some(list) = self.offset_list() else { return false };
        let Some(at) = list.iter().position(|o| *o != 0 && self.data + *o as usize == entry) else { return false };
        if !plainly_writable(offs, 4 * n) || !put32(self.header + 0x14, (n - 1) as u32) {
            return false;
        }
        // Shorter first, then the tail moves down: a lookup meanwhile still sees every other part.
        store_u32s((at + 1..n).map(|j| (offs + 4 * (j - 1), list[j])));
        true
    }
    /// Puts `entry` in at its sorted place. The tail moves up one at a time from
    /// the end, so a lookup running meanwhile always sees every part.
    fn insert(&self, entry: usize, hash: u32) -> Result<(), String> {
        let n = self.count();
        let cap = u32_at(self.header + 0x10).unwrap_or(0) as usize;
        if n + 1 > cap {
            return Err(format!("the part catalog is full ({n} of {cap})"));
        }
        let offset = entry.checked_sub(self.data).filter(|o| *o < 1 << 32).ok_or("the new part is out of the catalog's reach")?;
        let at = self.position(hash).ok_or("the part catalog could not be read")?;
        let offs = self.offsets();
        let list = self.offset_list().ok_or("the part catalog could not be read")?;
        if !plainly_writable(offs, 4 * (n + 1)) {
            return Err("the part catalog is not plain memory".into());
        }
        store_u32s((at..n).rev().map(|j| (offs + 4 * (j + 1), list[j])).chain(std::iter::once((offs + 4 * at, offset as u32))));
        if !put32(self.header + 0x14, (n + 1) as u32) {
            return Err("the part catalog could not be written".into());
        }
        Ok(())
    }
}

/// A part's slot (from its meta).
fn part_slot(part: usize) -> Option<u32> {
    u32_at(u64_at(part + 0x10)? + 0x0c)
}
/// A part's item key (from its meta).
fn part_item(part: usize) -> Option<u32> {
    u32_at(u64_at(part + 0x10)? + 0x10)
}
fn pieces(part: usize) -> Vec<usize> {
    let n = u32_at(part + 0x2c).unwrap_or(0) as usize;
    if n > 64 {
        return Vec::new();
    }
    let Some(p) = u64_at(part + 0x30) else { return Vec::new() };
    bytes(p, 8 * n).map(|b| b.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap()) as usize).collect()).unwrap_or_default()
}
/// A kit's own parts: {cap +0x68, count +0x6c, pointers +0x70}.
fn kit_parts(kit: usize) -> Vec<usize> {
    let n = u32_at(kit + 0x6c).unwrap_or(0) as usize;
    if n > 4096 {
        return Vec::new();
    }
    let Some(p) = u64_at(kit + 0x70) else { return Vec::new() };
    bytes(p, 8 * n).map(|b| b.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap()) as usize).collect()).unwrap_or_default()
}

struct Game {
    base: usize,
    parts: Catalog,
    kits: Catalog,
    db: usize,
}

impl Game {
    fn new(base: usize) -> Option<Game> {
        let data = u64_at(base + DATA_BASE).filter(|d| *d != 0)?;
        let parts = Catalog { header: u64_at(base + PART_CATALOG).filter(|d| *d != 0)?, data };
        let kits = Catalog { header: u64_at(base + KIT_CATALOG).filter(|d| *d != 0)?, data };
        let db = u64_at(base + ITEM_DB).filter(|d| *d != 0)?;
        Some(Game { base, parts, kits, db })
    }
    fn item(&self, key: u32) -> Option<usize> {
        find_record(u64_at(self.db + DB_ENTRIES)?, u16_at(self.db + DB_COUNT)? as usize, DB_ENTRY_SIZE, key)
    }
    fn attrs(&self, key: u32) -> Option<usize> {
        find_record(u64_at(self.db + DB_ATTRS)?, u16_at(self.db + DB_ATTRS_COUNT)? as usize, 0x30, key)
    }
    fn cost(&self, key: u32) -> Option<usize> {
        let table = u64_at(self.base + COST_TABLE)?;
        find_record(u64_at(table + 0x30)?, u16_at(table + 0x38)? as usize, 0x28, key)
    }
    /// The {currency, amount} list pointer's address of an item's price.
    fn price_list_slot(&self, key: u32) -> Option<usize> {
        let record = self.cost(key)?;
        let entries = u64_at(record + 0x18)?;
        (0..u16_at(record + 0x20)? as usize).map(|i| entries + 0x30 * i).find(|e| u32_at(*e) == Some(COST_PRICE)).map(|e| e + 0x10)
    }
    /// What the parts need has been loaded: the catalogs and the item database.
    /// Names and prices come later and are added when their tables show up.
    fn ready(&self) -> bool {
        self.parts.count() > 1000
            && self.kits.count() > 10
            && OPTIONS.iter().all(|o| self.parts.find(o.source).is_some() && self.item(o.item).is_some())
            && self.parts.find(BONE_LIST_TEMPLATE).is_some()
    }
}

/// Room for our part entries: a zero page at the top of the game's data arena
/// (the catalog's u32 offsets cannot reach our own memory).
fn arena_room(data: usize) -> Option<usize> {
    let first = query(data)?;
    if first.state != MEM_COMMIT {
        return None;
    }
    let mut end = first.base + first.size;
    while let Some(info) = query(end) {
        if info.state != MEM_COMMIT || info.allocation_base != first.allocation_base || info.protect != PAGE_READWRITE {
            break;
        }
        end = info.base + info.size;
    }
    let end = end.min(data + 0xffff_f000) & !0xfff;
    (1..=256).map(|i| end - 0x1000 * i).filter(|p| *p >= data).find(|p| bytes(*p, 0x1000).is_some_and(|b| b.iter().all(|x| *x == 0)))
}

// ---------------------------------------------------------------- building

/// What the mod has put in place for one option, to check and put back.
struct Built {
    part_hash: u32,
    label: u32,
    entry: usize,
    db_entry: usize,
    db_class: Vec<u8>,
    item: u32,
    name_value: usize,
    /// Filled in once the attribute table is there.
    name_slots: Vec<usize>,
    /// Filled in once the cost table is there (0 until then).
    price_slot: usize,
    price_list: usize,
    text: usize,
}

fn build(game: &Game, own: &mut Arena, room: usize, o: &Option_, index: usize) -> Result<Built, String> {
    let fail = |what: &str| format!("{}: {what}", o.what);
    let part_hash = joaat(o.part);
    let label = joaat(o.label);
    let source = game.parts.find(o.source).ok_or_else(|| fail("the stock part to copy is missing"))?;
    let source_meta = u64_at(source + 0x10).ok_or_else(|| fail("the stock part cannot be read"))?;
    if u64_at(source) != Some(game.base + PART_VTABLE) || part_slot(source) != Some(o.slot) {
        return Err(fail("the stock part is not what this mod knows"));
    }
    let db_entry = game.item(o.item).ok_or_else(|| fail("the item is missing"))?;
    if u32_at(db_entry + DB_TYPE) != Some(ITEM_TYPE_VEHICLE_MOD) {
        return Err(fail("the item is not a vehicle mod"));
    }
    let held = u32_at(db_entry + DB_PART).unwrap_or(0);
    if held != part_hash && game.parts.find(held).is_some() {
        return Err(fail("the item is in use by the game"));
    }
    if game.parts.find(part_hash).is_some() {
        return Err(fail("a part of this name is already there"));
    }
    let source_item = game.item(part_item(source).unwrap_or(0)).ok_or_else(|| fail("the stock part's item is missing"))?;
    let db_class = bytes(source_item + DB_CLASS, 0x10).ok_or_else(|| fail("the stock item cannot be read"))?;

    // The bone-hide piece, from the template's.
    let template = pieces(game.parts.find(BONE_LIST_TEMPLATE).unwrap_or(0)).first().copied().unwrap_or(0);
    let template_list = u64_at(template + 0x10).unwrap_or(0);
    if u64_at(template) != Some(game.base + PIECE_REF_VTABLE) || u64_at(template_list) != Some(game.base + BONE_LIST_VTABLE) {
        return Err(fail("the bone-hide template is not what this mod knows"));
    }
    let hide_hash = joaat(&format!("{}_hide", o.part));
    let bones = own.put(&words32(o.bones)).ok_or("out of memory")?;
    let mut list = bytes(template_list, 0x28).ok_or("template unreadable")?;
    set32(&mut list, 0x08, hide_hash);
    set32(&mut list, 0x10, o.bones.len() as u32);
    set32(&mut list, 0x14, o.bones.len() as u32);
    set64(&mut list, 0x18, bones);
    let list = own.put(&list).ok_or("out of memory")?;
    let mut hide = bytes(template, 0x30).ok_or("template unreadable")?;
    set64(&mut hide, 0x10, list);
    set32(&mut hide, 0x20, hide_hash);
    let hide = own.put(&hide).ok_or("out of memory")?;

    let mut parts_list = Vec::new();
    let mut traits = Vec::new();
    if o.group {
        let group = pieces(source).into_iter().find(|p| u32_at(p + 0x20) == Some(PIECE_MIRRORS_GROUP)).ok_or_else(|| fail("the stock part has no MIRRORS group"))?;
        parts_list.push(group);
        traits.push(TRAIT_GROUP);
    }
    parts_list.push(hide);
    traits.push(TRAIT_BONE_HIDE);
    let hashes: Vec<u32> = parts_list.iter().map(|p| u32_at(p + 0x20).unwrap_or(0)).collect();
    let n = parts_list.len() as u32;

    let mut meta = bytes(source_meta, 0x48).ok_or("stock meta unreadable")?;
    set32(&mut meta, 0x08, part_hash);
    set32(&mut meta, 0x0c, o.slot);
    set32(&mut meta, 0x10, o.item);
    meta[0x20..0x30].fill(0); // no models
    set32(&mut meta, 0x30, n);
    set32(&mut meta, 0x34, n);
    set64(&mut meta, 0x38, own.put(&words32(&hashes)).ok_or("out of memory")?);
    let meta = own.put(&meta).ok_or("out of memory")?;

    let mut entry = bytes(source, 0x80).ok_or("stock part unreadable")?;
    set64(&mut entry, 0x10, meta);
    set32(&mut entry, 0x20, part_hash);
    set32(&mut entry, 0x28, n);
    set32(&mut entry, 0x2c, n);
    set64(&mut entry, 0x30, own.put(&words64(&parts_list)).ok_or("out of memory")?);
    set32(&mut entry, 0x48, n);
    set32(&mut entry, 0x4c, n);
    set64(&mut entry, 0x50, own.put(&words32(&traits)).ok_or("out of memory")?);
    set64(&mut entry, 0x58, traits.iter().fold(0usize, |m, t| m | 1 << t));
    entry[0x70] = 0; // no leading models
    entry[0x71] = 0;
    let at = room + 0x80 * index;
    if !write(at, &entry) {
        return Err(fail("the part could not be written"));
    }

    let name_value = own.put(&label.to_le_bytes()).ok_or("out of memory")?;
    let mut text = o.text.as_bytes().to_vec();
    text.push(0);
    let text = own.put(&text).ok_or("out of memory")?;

    Ok(Built { part_hash, label, entry: at, db_entry, db_class, item: o.item, name_value, name_slots: Vec::new(), price_slot: 0, price_list: 0, text })
}

/// Finds the item's name attributes and price once their tables are loaded.
/// Returns what was found this time.
fn attach(game: &Game, own: &mut Arena, b: &mut Built, price: u32) -> Vec<&'static str> {
    let mut found = Vec::new();
    if b.name_slots.is_empty()
        && let Some(record) = game.attrs(b.item)
    {
        let attrs = u64_at(record + 0x10).unwrap_or(0);
        b.name_slots = (0..u16_at(record + 0x18).unwrap_or(0) as usize)
            .map(|i| attrs + 24 * i)
            .filter(|a| matches!(u32_at(*a), Some(ATTR_NAME | ATTR_SHORT_NAME)))
            .map(|a| a + 8)
            .collect();
        if !b.name_slots.is_empty() {
            found.push("name");
        }
    }
    if b.price_slot == 0
        && let Some(slot) = game.price_list_slot(b.item)
        && let Some(currency) = u64_at(slot).and_then(u32_at)
        && let Some(list) = own.put(&words32(&[currency, price]))
    {
        b.price_slot = slot;
        b.price_list = list;
        found.push("price");
    }
    found
}

/// Puts back whatever of `b` the game does not have (all of it the first time).
/// Returns what had to be put back.
fn ensure(game: &Game, b: &Built) -> Vec<&'static str> {
    let mut fixed = Vec::new();
    if game.parts.find(b.part_hash) != Some(b.entry) {
        game.parts.remove(b.entry);
        if game.parts.insert(b.entry, b.part_hash).is_ok() {
            fixed.push("catalog");
        }
    }
    if bytes(b.db_entry + DB_CLASS, 0x10).is_some_and(|c| c[..8] != b.db_class[..8] || c[0xc..0x10] != b.db_class[0xc..0x10]) {
        let _ = write(b.db_entry + DB_CLASS, &b.db_class[..8]);
        let _ = write(b.db_entry + DB_CLASS_HASH, &b.db_class[0xc..0x10]);
        fixed.push("camera");
    }
    if u32_at(b.db_entry + DB_PART).is_some_and(|p| p != b.part_hash) {
        let _ = put32(b.db_entry + DB_PART, b.part_hash);
        fixed.push("item");
    }
    for slot in &b.name_slots {
        if u64_at(*slot).is_some_and(|v| v != b.name_value) {
            let _ = put64(*slot, b.name_value);
            fixed.push("name");
        }
    }
    if b.price_slot != 0 && u64_at(b.price_slot).is_some_and(|v| v != b.price_list) {
        let _ = put64(b.price_slot, b.price_list);
        fixed.push("price");
    }
    fixed
}

/// The bike kits and which of our parts each gets: [(kit, parts)]. A kit only
/// counts if it really has the slot the option replaces.
fn bike_kits(game: &Game, built: &[Built]) -> Vec<(usize, Vec<usize>)> {
    game.kits
        .all()
        .into_iter()
        .filter_map(|kit| {
            let hash = u32_at(kit + 0x20)?;
            let slots: HashSet<u32> = kit_parts(kit).into_iter().filter_map(part_slot).collect();
            let parts: Vec<usize> =
                OPTIONS.iter().zip(built).filter(|(o, _)| o.kits.contains(&hash) && slots.contains(&o.slot)).map(|(_, b)| b.entry).collect();
            (!parts.is_empty()).then_some((kit, parts))
        })
        .collect()
}

/// Adds our parts to a kit's own list (a new list: the old one may be shared).
fn add_to_kit(own: &mut Arena, kit: usize, ours: &[usize]) -> bool {
    let mut list = kit_parts(kit);
    let missing: Vec<usize> = ours.iter().copied().filter(|p| !list.contains(p)).collect();
    if missing.is_empty() {
        return false;
    }
    list.extend(missing);
    let Some(at) = own.put(&words64(&list)) else { return false };
    let n = list.len() as u32;
    // The list first, then its count: the game never reads past what is there.
    put64(kit + 0x70, at) && write(kit + 0x68, &words32(&[n, n]))
}

// ---------------------------------------------------------------- names

/// A text map: 16-slot groups (16 control bytes, then 16 x {u32 key, u32, u64 record}).
const GROUP_SIZE: usize = 0x110;

fn text_lookup(table: usize, groups: usize, key: u32) -> Option<Option<usize>> {
    let mut g = (key as usize >> 7) & (groups - 1);
    for _ in 0..groups {
        let at = table + g * GROUP_SIZE;
        let ctrl = bytes(at, 16)?;
        for (j, c) in ctrl.iter().enumerate() {
            if *c == (key & 0x7f) as u8 && u32_at(at + 16 + 16 * j)? == key {
                return Some(Some(at + 16 + 16 * j));
            }
        }
        if ctrl.contains(&0x80) {
            return Some(None);
        }
        g = (g + 1) & (groups - 1);
    }
    Some(None)
}

fn text_insert(table: usize, groups: usize, key: u32, record: usize) -> bool {
    let mut g = (key as usize >> 7) & (groups - 1);
    for _ in 0..groups {
        let at = table + g * GROUP_SIZE;
        let Some(ctrl) = bytes(at, 16) else { return false };
        if let Some(j) = ctrl.iter().position(|c| *c == 0x80) {
            // The slot first, then its control byte: a reader sees all of it or none.
            let mut slot = [0u8; 16];
            set32(&mut slot, 0, key);
            set64(&mut slot, 8, record);
            return write(at + 16 + 16 * j, &slot) && write(at + j, &[(key & 0x7f) as u8]);
        }
        g = (g + 1) & (groups - 1);
    }
    false
}

/// The loaded text maps that hold the shop's part names: [(table, groups)].
/// They come and go as the game streams; each starts on a 64 KB boundary.
fn text_maps(game: &Game, heap: usize) -> Vec<(usize, usize)> {
    let vtable = (game.base + TEXT_MAP_VTABLE) as u64;
    let mut found = Vec::new();
    let mut address = heap;
    while let Some(info) = query(address) {
        if info.allocation_base != heap {
            break;
        }
        let end = info.base + info.size;
        if info.state == MEM_COMMIT && info.protect == PAGE_READWRITE {
            let mut s = (info.base + 0xffff) & !0xffff;
            while s + 0x60 <= end {
                if let Some(head) = bytes(s, 0x18)
                    && head[..8] == vtable.to_le_bytes()
                    && &head[0x10..0x15] == b"0DRPz"
                    && let Some(h) = u64_at(s + 8).filter(|h| *h > s && *h + 0x28 < end)
                    && let (Some(groups), Some(table)) = (u32_at(h + 0x18), u64_at(h + 0x20))
                {
                    let groups = groups as usize;
                    if table == s + 0x60
                        && groups.is_power_of_two()
                        && groups <= 4096
                        && table + groups * GROUP_SIZE <= h
                        && matches!(text_lookup(table, groups, TEXT_SPORT_MIRRORS), Some(Some(_)))
                    {
                        found.push((table, groups));
                    }
                }
                s += 0x1_0000;
            }
        }
        address = end;
    }
    found
}

/// Gives every loaded map our names. Returns how many were added.
fn add_names(game: &Game, heap: usize, built: &[Built], records: &mut [usize], own: &mut Arena) -> usize {
    let mut added = 0;
    for (table, groups) in text_maps(game, heap) {
        let Some(Some(sport)) = text_lookup(table, groups, TEXT_SPORT_MIRRORS) else { continue };
        let Some(vtable) = u64_at(sport + 8).and_then(u64_at) else { continue };
        for (b, record) in built.iter().zip(records.iter_mut()) {
            if *record == 0 {
                *record = own.put(&words64(&[vtable, b.text])).unwrap_or(0);
            }
            if *record != 0 && text_lookup(table, groups, b.label) == Some(None) && text_insert(table, groups, b.label, *record) {
                added += 1;
            }
        }
    }
    added
}

// ---------------------------------------------------------------- options

fn default_options() -> String {
    format!(
        "; BikeStripper: the \"No Mirrors\" and \"No Plate\" options of the bike mod shops.\n\
         ; Prices in dollars (0 = free). Saving this file changes them in a running game.\n\
         [prices]\n\
         no_mirrors = {PRICE_DEFAULT}\n\
         no_plate = {PRICE_DEFAULT}\n"
    )
}

/// Prices of [No Mirrors, No Plate] and the lines that could not be used.
fn parse_options(text: &str) -> ([u32; 2], Vec<String>) {
    let mut prices = [PRICE_DEFAULT; 2];
    let mut problems = Vec::new();
    for (number, raw) in text.lines().enumerate() {
        let line = raw.split([';', '#']).next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            problems.push(format!("line {}: no '=' in \"{}\"", number + 1, raw.trim()));
            continue;
        };
        let index = match key.trim().to_ascii_lowercase().as_str() {
            "no_mirrors" => 0,
            "no_plate" => 1,
            other => {
                problems.push(format!("line {}: unknown setting \"{other}\"", number + 1));
                continue;
            }
        };
        match value.trim().trim_start_matches('$').replace(',', "").parse::<i64>() {
            Ok(v) if (0..=PRICE_MAX).contains(&v) => prices[index] = v as u32,
            _ => problems.push(format!("line {}: the price must be a whole number from 0 to {PRICE_MAX}", number + 1)),
        }
    }
    (prices, problems)
}

// ---------------------------------------------------------------- log

fn own_folder(module: usize) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut name = vec![0u16; 4096];
    // SAFETY: our own buffer and its length; `module` is this DLL's handle.
    let n = unsafe { GetModuleFileNameW(module as *mut c_void, name.as_mut_ptr(), name.len() as u32) } as usize;
    if n == 0 || n >= name.len() {
        return None;
    }
    PathBuf::from(std::ffi::OsString::from_wide(&name[..n])).parent().map(Path::to_path_buf)
}

fn clock(unix_seconds: u64) -> Option<String> {
    let file_time = unix_seconds.checked_add(11_644_473_600)?.checked_mul(10_000_000)?;
    let mut utc = SystemTimeParts::default();
    let mut local = SystemTimeParts::default();
    // SAFETY: valid pointers to our own values; a FILETIME is 64 bits, low half first.
    let ok = unsafe { FileTimeToSystemTime(&file_time, &mut utc) != 0 && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0 };
    ok.then(|| format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", local.year, local.month, local.day, local.hour, local.minute, local.second))
}

struct Log {
    file: Option<fs::File>,
    lines: usize,
}

impl Log {
    fn open(path: &Path) -> Log {
        Log { file: fs::File::create(path).ok(), lines: 0 }
    }
    fn line(&mut self, text: &str) {
        if self.lines >= LOG_LINES_MAX {
            return;
        }
        self.lines += 1;
        if let Some(file) = &mut self.file {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let _ = writeln!(file, "{}  {text}", clock(now).unwrap_or_else(|| now.to_string()));
            let _ = file.flush();
        }
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn load_options(path: &Path, log: &mut Log) -> [u32; 2] {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => {
            match fs::write(path, default_options()) {
                Ok(()) => log.line(&format!("made {} with the default prices", path.display())),
                Err(error) => log.line(&format!("could not make {}: {error}", path.display())),
            }
            default_options()
        }
    };
    let (prices, problems) = parse_options(&text);
    for problem in problems {
        log.line(&format!("{OPTIONS_FILE}: {problem}"));
    }
    prices
}

// ---------------------------------------------------------------- the mod

fn run(module: usize) {
    let Some(folder) = own_folder(module) else { return };
    let mut log = Log::open(&folder.join(LOG_FILE));
    log.line(&format!("BikeStripper {} started", env!("CARGO_PKG_VERSION")));
    let ini = folder.join(OPTIONS_FILE);
    let mut prices = load_options(&ini, &mut log);
    let mut stamp = modified(&ini);

    let started = Instant::now();
    let game = loop {
        if let Some(base) = find_game() {
            log.line(&format!("game code found at {base:#x}; waiting for its data"));
            let mut seen = [false; 4];
            break loop {
                if let Some(game) = Game::new(base) {
                    let stages = [
                        ("part catalog", game.parts.count() > 1000),
                        ("kit catalog", game.kits.count() > 10),
                        ("item database", game.item(OPTIONS[0].item).is_some()),
                        ("stock parts", OPTIONS.iter().all(|o| game.parts.find(o.source).is_some())),
                    ];
                    for (i, (what, now)) in stages.iter().enumerate() {
                        if *now && !seen[i] {
                            seen[i] = true;
                            log.line(&format!("{what} loaded after {:.1} s", started.elapsed().as_secs_f32()));
                        }
                    }
                    if game.ready() {
                        break game;
                    }
                }
                if started.elapsed() > Duration::from_secs(1800) {
                    log.line("the game's data did not show up within 30 minutes: nothing is changed");
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            };
        }
        if started.elapsed() > Duration::from_secs(600) {
            log.line("the game's code was not found, or it is another version than this mod knows (made for 1.0.2.1): nothing is changed");
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    };

    let Some(mut own) = Arena::new(0x10_0000) else {
        log.line("could not get memory: nothing is changed");
        return;
    };
    let Some(room) = arena_room(game.parts.data) else {
        log.line("no room for the new parts in the game's data: nothing is changed");
        return;
    };
    let mut built = Vec::new();
    for (i, o) in OPTIONS.iter().enumerate() {
        match build(&game, &mut own, room, o, i) {
            Ok(b) => built.push(b),
            Err(e) => {
                log.line(&format!("{e}: nothing is changed"));
                return;
            }
        }
    }
    let t_built = started.elapsed().as_secs_f32();
    for b in &built {
        ensure(&game, b);
    }
    let t_catalog = started.elapsed().as_secs_f32();
    let kits = bike_kits(&game, &built);
    let mut added = 0;
    for (kit, parts) in &kits {
        added += add_to_kit(&mut own, *kit, parts) as usize;
    }
    let with = |part: usize| kits.iter().filter(|(_, parts)| parts.contains(&part)).count();
    let (mirror_bikes, plate_bikes) = (with(built[0].entry), with(built[1].entry));
    let found: Vec<bool> = built.iter().map(|b| game.parts.find(b.part_hash) == Some(b.entry)).collect();
    log.line(&format!(
        "steps: parts built {t_built:.2} s, in the catalog {t_catalog:.2} s, kits {:.2} s; catalog flags binary={} sorted={}",
        started.elapsed().as_secs_f32(),
        game.parts.binary(),
        game.parts.looks_sorted()
    ));
    log.line(&format!(
        "parts in place after {:.1} s: \"No Mirrors\" ${} on {mirror_bikes} of {} bikes, \"No Plate\" ${} on {plate_bikes} of {}; {added} kits changed; parts found by the game: {found:?}",
        started.elapsed().as_secs_f32(),
        prices[0],
        MIRROR_KITS.len(),
        prices[1],
        PLATE_KITS.len()
    ));

    // Setup is done: from here on it is a background watch.
    // SAFETY: lowers only this thread's priority.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let heap = query(game.db).map(|i| i.allocation_base).unwrap_or(0);
    let mut records = vec![0usize; built.len()];
    let mut names_logged = false;
    let mut tick = 0u64;
    loop {
        for (b, price) in built.iter_mut().zip(prices) {
            let found = attach(&game, &mut own, b, price);
            if !found.is_empty() {
                ensure(&game, b);
                log.line(&format!("{} {found:?} set after {:.1} s", if b.part_hash == joaat(OPTIONS[0].part) { "No Mirrors" } else { "No Plate" }, started.elapsed().as_secs_f32()));
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        tick += 1;
        if heap != 0 {
            let n = add_names(&game, heap, &built, &mut records, &mut own);
            if n > 0 && !names_logged {
                log.line("names added to the game's text (logged once; the game reloads it now and then)");
                names_logged = true;
            }
        }
        if tick % 4 != 0 {
            continue;
        }
        for b in &built {
            let fixed = ensure(&game, b);
            if !fixed.is_empty() {
                log.line(&format!("put back after the game reloaded: {fixed:?}"));
            }
        }
        for (kit, parts) in &kits {
            if add_to_kit(&mut own, *kit, parts) {
                log.line(&format!("bike kit {kit:#x} reloaded: options added again"));
            }
        }
        let now = modified(&ini);
        if now != stamp {
            stamp = now;
            std::thread::sleep(Duration::from_millis(200)); // let the editor finish writing
            prices = load_options(&ini, &mut log);
            for (b, price) in built.iter().zip(prices) {
                if b.price_list != 0 {
                    let _ = put32(b.price_list + 4, price);
                }
            }
            log.line(&format!("prices now: \"No Mirrors\" ${}, \"No Plate\" ${}", prices[0], prices[1]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn write_default_ini() {
        let path = std::env::var("BIKESTRIPPER_INI").expect("BIKESTRIPPER_INI");
        fs::write(path, default_options()).unwrap();
    }

    #[test]
    fn hashes_are_the_games() {
        assert_eq!(joaat("plate_position"), SLOT_PLATE);
        assert_eq!(joaat("mirror_l"), 0x5a32_3121);
        assert_eq!(joaat("mirror_r"), 0x70e8_de62);
        assert_eq!(joaat("platelight"), 0xc2a3_b491);
        assert_eq!(joaat("bikemod_no_mirrors"), 0xc859_05d6);
        assert_eq!(joaat("bikemod_no_plate"), 0xb77d_1652);
        assert_eq!(joaat("BIKEMOD_NO_MIRRORS_NAME"), 0x6929_f403);
        assert_eq!(joaat("BIKEMOD_NO_PLATE_NAME"), 0x29fa_30ab);
    }

    #[test]
    fn every_plate_bike_also_gets_no_mirrors() {
        assert!(PLATE_KITS.iter().all(|k| MIRROR_KITS.contains(k)));
        let unique: HashSet<u32> = MIRROR_KITS.iter().copied().collect();
        assert_eq!(unique.len(), MIRROR_KITS.len());
    }

    #[test]
    fn default_ini_reads_back() {
        let (prices, problems) = parse_options(&default_options());
        assert_eq!(prices, [PRICE_DEFAULT, PRICE_DEFAULT]);
        assert!(problems.is_empty());
    }

    #[test]
    fn prices_are_read_and_bad_lines_reported() {
        let (prices, problems) = parse_options("[prices]\nno_mirrors = $1,500\nno_plate=0 ; free\nno_plate = -3\nfoo = 1\nbar\n");
        assert_eq!(prices, [1500, 0]);
        assert_eq!(problems.len(), 3);
    }

    #[test]
    fn own_memory_is_read_and_written() {
        let mut own = Arena::new(0x1000).unwrap();
        let at = own.put(&words32(&[1, 2, 3])).unwrap();
        assert_eq!(u32_at(at + 4), Some(2));
        assert!(put32(at + 8, 7));
        assert_eq!(u32_at(at + 8), Some(7));
        assert_eq!(u32_at(0x10), None);
        assert!(!put32(0x10, 1));
    }

    #[test]
    fn sorted_records_are_found() {
        let mut own = Arena::new(0x1000).unwrap();
        let recs: Vec<u8> = [3u32, 9, 12, 40].iter().flat_map(|k| [k.to_le_bytes().to_vec(), vec![0u8; 12]].concat()).collect();
        let at = own.put(&recs).unwrap();
        assert_eq!(find_record(at, 4, 16, 12), Some(at + 32));
        assert_eq!(find_record(at, 4, 16, 10), None);
        assert_eq!(find_record(at, 4, 16, 41), None);
    }

    #[test]
    fn catalog_insert_keeps_order() {
        let mut own = Arena::new(0x10000).unwrap();
        let data = own.take(0x8000).unwrap();
        let mut offsets = Vec::new();
        for (i, h) in [10u32, 20, 30, 40].iter().enumerate() {
            let off = 0x100 + 0x80 * i;
            put32(data + off + 0x20, *h);
            offsets.push(off as u32);
        }
        let mut offs = offsets.clone();
        offs.resize(8, 0);
        let offs = own.put(&words32(&offs)).unwrap();
        let mut header = vec![0u8; 0x28];
        set32(&mut header, 0x10, 8);
        set32(&mut header, 0x14, 4);
        set64(&mut header, 0x18, offs);
        header[0x20] = 1; // binary search
        header[0x21] = 0;
        let cat = Catalog { header: own.put(&header).unwrap(), data };
        let new = data + 0x1000;
        put32(new + 0x20, 25);
        cat.insert(new, 25).unwrap();
        assert_eq!(cat.count(), 5);
        assert_eq!((0..5).map(|i| cat.hash(i).unwrap()).collect::<Vec<_>>(), vec![10, 20, 25, 30, 40]);
        assert_eq!(cat.find(25), Some(new));
        assert_eq!(cat.find(30), Some(data + 0x200));
        assert!(cat.binary());
        assert!(cat.remove(new));
        assert_eq!(cat.count(), 4);
        assert_eq!(cat.find(25), None);
        assert_eq!((0..4).map(|i| cat.hash(i).unwrap()).collect::<Vec<_>>(), vec![10, 20, 30, 40]);
    }

    #[test]
    fn text_map_insert_and_lookup() {
        let mut own = Arena::new(0x10000).unwrap();
        let groups = 4;
        let mut map = vec![0u8; groups * GROUP_SIZE];
        for g in 0..groups {
            map[g * GROUP_SIZE..g * GROUP_SIZE + 16].fill(0x80);
        }
        let table = own.put(&map).unwrap();
        assert_eq!(text_lookup(table, groups, 0x1234_5678), Some(None));
        assert!(text_insert(table, groups, 0x1234_5678, 0xdead_0000));
        let slot = text_lookup(table, groups, 0x1234_5678).unwrap().unwrap();
        assert_eq!(u64_at(slot + 8), Some(0xdead_0000));
        assert_eq!(u8::try_from(0x1234_5678u32 & 0x7f).unwrap(), bytes(table + ((0x1234_5678usize >> 7) & 3) * GROUP_SIZE, 1).unwrap()[0]);
    }
}
