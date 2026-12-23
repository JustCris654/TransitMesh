//! The binary form of the graph API (`docs/contracts.md` 1.3): the same types
//! as the JSON bodies, as rkyv archives that are read in place.

use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;

use chrono::{Datelike, NaiveDate};
use rkyv::api::high::{HighDeserializer, HighSerializer, HighValidator};
use rkyv::bytecheck::CheckBytes;
use rkyv::rancor::{Fallible, OptionExt, Source};
use rkyv::ser::allocator::ArenaHandle;
use rkyv::with::{ArchiveWith, DeserializeWith, SerializeWith};
use rkyv::{Archive, Archived, Place};
use serde::{de::DeserializeOwned, Serialize};

pub use rkyv::rancor::Error as ArchiveError;

/// Growable byte buffer aligned for every archived type.
pub type AlignedVec = rkyv::util::AlignedVec<16>;

/// Names the archived layout of the graph API types. An archive does not
/// describe itself, so both sides must agree on it before they exchange one.
///
/// `tests/doc_examples.rs` checks it against the archives of every graph API
/// example and prints the new value when a layout changes. A new variant at
/// the end of an enum does not show there: change the value by hand.
pub const RKYV_SCHEMA: &str = "928558c5";

/// A body of the graph API: both JSON and rkyv can carry it. Built from
/// numbers, strings, `Option`, `Vec`, structs and enums only (no maps, sets or
/// shared pointers, see the rkyv version in the workspace `Cargo.toml`).
pub trait WireType:
    Serialize
    + DeserializeOwned
    + for<'a> rkyv::Serialize<HighSerializer<AlignedVec, ArenaHandle<'a>, ArchiveError>>
    + Archive<
        Archived: for<'a> CheckBytes<HighValidator<'a, ArchiveError>>
                      + rkyv::Deserialize<Self, HighDeserializer<ArchiveError>>,
    >
{
}

impl<T> WireType for T where
    T: Serialize
        + DeserializeOwned
        + for<'a> rkyv::Serialize<HighSerializer<AlignedVec, ArenaHandle<'a>, ArchiveError>>
        + Archive<
            Archived: for<'a> CheckBytes<HighValidator<'a, ArchiveError>>
                          + rkyv::Deserialize<T, HighDeserializer<ArchiveError>>,
        >
{
}

/// The archive of `value`.
pub fn encode<T: WireType>(value: &T) -> Result<AlignedVec, ArchiveError> {
    rkyv::to_bytes(value)
}

/// The value of an archive, or of a part of one.
pub fn decode<T: WireType>(archived: &T::Archived) -> Result<T, ArchiveError> {
    rkyv::deserialize(archived)
}

/// An rkyv archive of `T` that passed validation once and is never changed
/// again. Dereferences to the archived value, without decoding anything.
pub struct ValidatedArchive<T> {
    bytes: AlignedVec,
    _value: PhantomData<fn() -> T>,
}

impl<T: WireType> ValidatedArchive<T> {
    /// Checks that `bytes` hold an archive of `T`: bounds, alignment, UTF-8,
    /// enum discriminants. Dates are range-checked when they are decoded.
    pub fn new(bytes: AlignedVec) -> Result<Self, ArchiveError> {
        rkyv::access::<T::Archived, ArchiveError>(&bytes)?;
        Ok(ValidatedArchive {
            bytes,
            _value: PhantomData,
        })
    }

    pub fn from_value(value: &T) -> Result<Self, ArchiveError> {
        ValidatedArchive::new(encode(value)?)
    }

    pub fn to_value(&self) -> Result<T, ArchiveError> {
        decode(&**self)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl<T: WireType> Deref for ValidatedArchive<T> {
    type Target = T::Archived;

    #[inline]
    fn deref(&self) -> &T::Archived {
        // SAFETY: `new`, the only constructor, validated `bytes` as an archive
        // of `T`. The field is private and nothing here hands out a mutable
        // reference to it, and moving an `AlignedVec` does not move its heap
        // buffer.
        unsafe { rkyv::access_unchecked::<T::Archived>(&self.bytes) }
    }
}

impl<T> fmt::Debug for ValidatedArchive<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ValidatedArchive({} bytes)", self.bytes.len())
    }
}

/// Archives a [`NaiveDate`] as its day number from 0001-01-01 (chrono's own
/// rkyv support is for rkyv 0.7).
pub struct DateAsDays;

impl ArchiveWith<NaiveDate> for DateAsDays {
    type Archived = Archived<i32>;
    type Resolver = ();

    fn resolve_with(date: &NaiveDate, (): (), out: Place<Archived<i32>>) {
        date.num_days_from_ce().resolve((), out);
    }
}

impl<S: Fallible + ?Sized> SerializeWith<NaiveDate, S> for DateAsDays {
    fn serialize_with(_: &NaiveDate, _: &mut S) -> Result<(), S::Error> {
        Ok(())
    }
}

impl<D> DeserializeWith<Archived<i32>, NaiveDate, D> for DateAsDays
where
    D: Fallible<Error: Source> + ?Sized,
{
    fn deserialize_with(days: &Archived<i32>, _: &mut D) -> Result<NaiveDate, D::Error> {
        NaiveDate::from_num_days_from_ce_opt(days.to_native()).into_error()
    }
}
