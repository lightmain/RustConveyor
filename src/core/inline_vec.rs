//! Small, strictly bounded lists without heap storage or unsafe code.
use crate::Error;

#[derive(Clone)]
pub(crate) struct InlineVec<T, const N: usize> {
    entries: [Option<T>; N],
    len: usize,
}

impl<T, const N: usize> Default for InlineVec<T, N> {
    fn default() -> Self {
        Self {
            entries: std::array::from_fn(|_| None),
            len: 0,
        }
    }
}

impl<T, const N: usize> InlineVec<T, N> {
    pub fn push(&mut self, value: T) -> Result<(), Error> {
        if self.len == N {
            return Err(Error::Invariant);
        }
        self.entries[self.len] = Some(value);
        self.len += 1;
        Ok(())
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn clear(&mut self) {
        for entry in &mut self.entries[..self.len] {
            *entry = None;
        }
        self.len = 0;
    }
    pub fn as_slice(&self) -> &[Option<T>] {
        &self.entries[..self.len]
    }
    pub fn as_mut_slice(&mut self) -> &mut [Option<T>] {
        &mut self.entries[..self.len]
    }
    pub fn first(&self) -> Option<&T> {
        self.entries.first().and_then(Option::as_ref)
    }
    pub fn iter(&self) -> std::iter::Flatten<std::slice::Iter<'_, Option<T>>> {
        self.entries[..self.len].iter().flatten()
    }
    pub fn sort_by(&mut self, mut compare: impl FnMut(&T, &T) -> std::cmp::Ordering) {
        self.entries[..self.len].sort_by(|a, b| compare(a.as_ref().unwrap(), b.as_ref().unwrap()));
    }
}

impl<T, const N: usize> std::ops::Index<usize> for InlineVec<T, N> {
    type Output = T;
    fn index(&self, index: usize) -> &T {
        self.entries[..self.len][index].as_ref().unwrap()
    }
}
impl<'a, T, const N: usize> IntoIterator for &'a InlineVec<T, N> {
    type Item = &'a T;
    type IntoIter = std::iter::Flatten<std::slice::Iter<'a, Option<T>>>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, T, const N: usize> IntoIterator for &'a mut InlineVec<T, N> {
    type Item = &'a mut T;
    type IntoIter = std::iter::Flatten<std::slice::IterMut<'a, Option<T>>>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries[..self.len].iter_mut().flatten()
    }
}
