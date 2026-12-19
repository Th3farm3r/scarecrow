//! A short list of IDs that is nearly always one long. The node keeps one
//! for each share's children, each share height and each block height, so it
//! holds a single ID in place and makes a list only for two or more: a `Vec`
//! would take room for four at its first push. See Q143.

use crate::Hash256;

/// IDs in order of arrival.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Hashes {
    /// None, and nothing allocated.
    #[default]
    None,
    /// Exactly one, held in place.
    One(Hash256),
    /// Two or more.
    Many(Vec<Hash256>),
}

impl Hashes {
    /// Adds an ID at the end.
    pub fn push(&mut self, id: Hash256) {
        *self = match std::mem::take(self) {
            Hashes::None => Hashes::One(id),
            Hashes::One(first) => Hashes::Many(vec![first, id]),
            Hashes::Many(mut ids) => {
                ids.push(id);
                Hashes::Many(ids)
            }
        };
    }

    /// Keeps only the IDs for which `keep` is true, in their order.
    pub fn retain(&mut self, mut keep: impl FnMut(&Hash256) -> bool) {
        *self = match std::mem::take(self) {
            Hashes::One(id) if keep(&id) => Hashes::One(id),
            Hashes::None | Hashes::One(_) => Hashes::None,
            Hashes::Many(mut ids) => {
                ids.retain(|id| keep(id));
                match ids.as_slice() {
                    [] => Hashes::None,
                    [id] => Hashes::One(*id),
                    _ => Hashes::Many(ids),
                }
            }
        };
    }

    /// The IDs in order of arrival.
    pub fn as_slice(&self) -> &[Hash256] {
        match self {
            Hashes::None => &[],
            Hashes::One(id) => std::slice::from_ref(id),
            Hashes::Many(ids) => ids,
        }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        matches!(self, Hashes::None)
    }
}

#[cfg(test)]
mod tests {
    use super::Hashes;
    use crate::Hash256;

    fn id(byte: u8) -> Hash256 {
        Hash256([byte; 32])
    }

    #[test]
    fn ids_keep_their_order_as_they_come_and_go() {
        let mut hashes = Hashes::default();
        assert!(hashes.is_empty());
        assert_eq!(hashes.as_slice(), &[]);
        hashes.push(id(1));
        assert_eq!(hashes, Hashes::One(id(1)));
        hashes.push(id(2));
        hashes.push(id(3));
        assert_eq!(hashes.as_slice(), &[id(1), id(2), id(3)]);
        hashes.retain(|kept| *kept != id(2));
        assert_eq!(hashes.as_slice(), &[id(1), id(3)]);
        hashes.retain(|kept| *kept != id(1));
        assert_eq!(hashes, Hashes::One(id(3)));
        hashes.retain(|kept| *kept != id(9));
        assert_eq!(hashes, Hashes::One(id(3)));
        hashes.retain(|_| false);
        assert!(hashes.is_empty());
    }

    #[test]
    fn one_id_takes_no_more_room_than_a_list() {
        assert_eq!(size_of::<Hashes>(), 40);
    }
}
