use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// A map for keys the engine makes itself: ids and handles, which are looked up many thousand
/// times a frame. The hash of the standard library guards against keys chosen to do harm, and
/// takes far longer. Do not use it for names from a file or from other computers.
pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;
pub type FastSet<K> = HashSet<K, BuildHasherDefault<FastHasher>>;

#[derive(Default, Clone, Copy)]
pub struct FastHasher(u64);

impl FastHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_u32(&mut self, word: u32) {
        self.add(word.into());
    }

    fn write_u64(&mut self, word: u64) {
        self.add(word);
    }

    fn write_usize(&mut self, word: usize) {
        self.add(word as u64);
    }

    /// The map looks at the lowest and at the highest bits, and only the upper ones are mixed well.
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_small_numbers_spread_well() {
        let spread = |keys: Vec<u64>| {
            let low: FastSet<u64> = keys.iter().map(|k| k & 1023).collect();
            let high: FastSet<u64> = keys.iter().map(|k| k >> 57).collect();
            assert!(low.len() > 550 && high.len() > 115, "{} {}", low.len(), high.len());
        };
        let hash = |f: &dyn Fn(&mut FastHasher)| {
            let mut hasher = FastHasher::default();
            f(&mut hasher);
            hasher.finish()
        };
        spread((0..1024u32).map(|n| hash(&|h| { h.write_u32(n); h.write_u32(1) })).collect());
        spread((0..1024).map(|_| hash(&|h| h.write(crate::EntityId::new().0.as_bytes()))).collect());
    }
}
