#![doc = include_str!("../README.md")]
#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![deny(unsafe_code)]

extern crate alloc;

use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::string::String;
use core::borrow::Borrow;
use core::cmp::Ordering;
use core::convert::TryFrom;
use core::error::Error;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::net::{AddrParseError, Ipv6Addr};
use core::ops::Deref;
use core::str::FromStr;
use memchr::{memchr, memchr2, memchr_iter, memrchr};
#[cfg(feature = "serde")]
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A [RFC 3987](https://www.ietf.org/rfc/rfc3987.html) IRI reference.
///
/// Instances of this type may be absolute or relative,
/// unlike [`Iri`].
///
/// ```
/// use oxiri::{Iri, IriRef};
///
/// // Parse and validate base IRI
/// let base_iri = IriRef::parse("../bar/baz")?;
///
/// // Validate and resolve relative IRI
/// let iri = base_iri.resolve(&IriRef::parse("bat#foo")?)?;
/// assert_eq!(iri.into_inner(), "../bar/bat#foo");
///
/// // IriRef's *can* also be absolute.
/// assert!(IriRef::parse("http://foo.com/bar/baz").is_ok());
///
/// // It is possible to build an IriRef from an Iri object
/// IriRef::from(Iri::parse("http://foo.com/bar")?);
/// # Result::<(), oxiri::IriParseError>::Ok(())
/// ```
#[derive(Clone, Copy)]
pub struct IriRef<T> {
    iri: T,
    positions: IriElementsPositions,
}

impl<T: Deref<Target = str>> IriRef<T> {
    /// Parses and validates the IRI-reference following the grammar from [RFC 3987](https://www.ietf.org/rfc/rfc3987.html).
    ///
    /// This operation keeps internally the `iri` parameter and does not allocate.
    ///
    /// Use [`parse_unchecked`](Self::parse_unchecked) if you already know the IRI is valid to get faster processing.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// IriRef::parse("//foo.com/bar/baz")?;
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    pub fn parse(iri: T) -> Result<Self, IriParseError> {
        let iri = Self::parse_unchecked(iri);
        validate_iri_ref(&iri)?;
        Ok(iri)
    }

    /// Variant of [`parse`](Self::parse) that assumes that the IRI is valid to skip validation.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// IriRef::parse_unchecked("//foo.com/bar/baz");
    /// ```
    pub fn parse_unchecked(iri: T) -> Self {
        let positions = find_iri_ref_positions(iri.as_ref());
        Self { iri, positions }
    }

    /// Validates and resolved a relative IRI against the current IRI
    /// following [RFC 3986](https://www.ietf.org/rfc/rfc3986.html) relative URI resolution algorithm.
    ///
    /// Use [`resolve_unchecked`](Self::resolve_unchecked) if you already know the IRI is valid to get faster processing.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let base_iri = IriRef::parse("//foo.com/bar/baz")?;
    /// let iri = base_iri.resolve(&IriRef::parse("bat#foo")?)?;
    /// assert_eq!(iri.into_inner(), "//foo.com/bar/bat#foo");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    pub fn resolve<T2: Deref<Target = str>>(
        &self,
        reference: &IriRef<T2>,
    ) -> Result<IriRef<String>, IriParseError> {
        let mut iri = String::new();
        let (positions, error) = resolve(self, reference, &mut iri);
        if let Some(error) = error {
            return Err(error.into());
        }
        Ok(IriRef { iri, positions })
    }

    /// Variant of [`resolve`](Self::resolve) that assumes that the resolve IRI is valid to skip validation.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let base_iri = IriRef::parse_unchecked("//foo.com/bar/baz");
    /// let iri = base_iri.resolve_unchecked(&IriRef::parse_unchecked("bat#foo"));
    /// assert_eq!(iri.into_inner(), "//foo.com/bar/bat#foo");
    /// ```
    pub fn resolve_unchecked<T2: Deref<Target = str>>(
        &self,
        reference: &IriRef<T2>,
    ) -> IriRef<String> {
        let mut iri = String::new();
        let (positions, _) = resolve(self, reference, &mut iri);
        IriRef { iri, positions }
    }

    /// Validates and resolved a relative IRI against the current IRI
    /// following [RFC 3986](https://www.ietf.org/rfc/rfc3986.html) relative URI resolution algorithm.
    ///
    /// It outputs the resolved IRI into `output_buffer` to avoid any memory allocation.
    ///
    /// Use [`resolve_into_unchecked`](Self::resolve_into_unchecked) if you already know the IRI is valid to get faster processing.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let base_iri = IriRef::parse("//foo.com/bar/baz")?;
    /// let mut result = String::new();
    /// let iri = base_iri.resolve_into(&IriRef::parse("bat#foo")?, &mut result)?;
    /// assert_eq!(result, "//foo.com/bar/bat#foo");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    pub fn resolve_into<T2: Deref<Target = str>>(
        &self,
        reference: &IriRef<T2>,
        output_buffer: &mut impl OutputBuffer,
    ) -> Result<(), IriParseError> {
        let (_, error) = resolve(self, reference, output_buffer);
        if let Some(error) = error {
            return Err(error.into());
        }
        Ok(())
    }

    /// Variant of [`resolve_into`](Self::resolve_into) that assumes that the resolved IRI is valid to skip validation.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let base_iri = IriRef::parse_unchecked("//foo.com/bar/baz");
    /// let mut result = String::new();
    /// let iri = base_iri.resolve_into_unchecked(&IriRef::parse_unchecked("bat#foo"), &mut result);
    /// assert_eq!(result, "//foo.com/bar/bat#foo");
    /// ```
    pub fn resolve_into_unchecked<T2: Deref<Target = str>>(
        &self,
        reference: &IriRef<T2>,
        output_buffer: &mut impl OutputBuffer,
    ) {
        resolve(self, reference, output_buffer);
    }

    /// Returns an `IriRef` borrowing this IRI's text.
    #[inline]
    pub fn as_ref(&self) -> IriRef<&str> {
        IriRef {
            iri: &self.iri,
            positions: self.positions,
        }
    }

    /// Returns the underlying IRI representation.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let iri = IriRef::parse("//example.com/foo")?;
    /// assert_eq!(iri.as_str(), "//example.com/foo");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.iri
    }

    /// Returns the underlying IRI representation.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let iri = IriRef::parse("//example.com/foo")?;
    /// assert_eq!(iri.into_inner(), "//example.com/foo");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn into_inner(self) -> T {
        self.iri
    }

    /// Whether this IRI is an absolute IRI reference or not.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// assert!(IriRef::parse("http://example.com/foo")?.is_absolute());
    /// assert!(!IriRef::parse("/foo")?.is_absolute());
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn is_absolute(&self) -> bool {
        self.positions.scheme_end != 0
    }

    /// Returns the IRI scheme if it exists.
    ///
    /// Beware: the scheme case is not normalized. Use case insensitive comparisons if you look for a specific scheme.
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let iri = IriRef::parse("hTTp://example.com")?;
    /// assert_eq!(iri.scheme(), Some("hTTp"));
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn scheme(&self) -> Option<&str> {
        if self.positions.scheme_end == 0 {
            None
        } else {
            Some(&self.iri[..self.positions.scheme_end - 1])
        }
    }

    /// Returns the IRI authority if it exists.
    ///
    /// Beware: the host case is not normalized. Use case insensitive comparisons if you look for a specific host.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let http = IriRef::parse("http://foo:pass@example.com:80/my/path")?;
    /// assert_eq!(http.authority(), Some("foo:pass@example.com:80"));
    ///
    /// let mailto = IriRef::parse("mailto:foo@bar.com")?;
    /// assert_eq!(mailto.authority(), None);
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn authority(&self) -> Option<&str> {
        if self.positions.scheme_end + 2 > self.positions.authority_end {
            None
        } else {
            Some(&self.iri[self.positions.scheme_end + 2..self.positions.authority_end])
        }
    }

    /// Returns the IRI path.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let http = IriRef::parse("http://foo:pass@example.com:80/my/path?foo=bar")?;
    /// assert_eq!(http.path(), "/my/path");
    ///
    /// let mailto = IriRef::parse("mailto:foo@bar.com")?;
    /// assert_eq!(mailto.path(), "foo@bar.com");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn path(&self) -> &str {
        &self.iri[self.positions.authority_end..self.positions.path_end]
    }

    /// Returns the IRI query if it exists.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let iri = IriRef::parse("http://example.com/my/path?query=foo#frag")?;
    /// assert_eq!(iri.query(), Some("query=foo"));
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn query(&self) -> Option<&str> {
        if self.positions.path_end >= self.positions.query_end {
            None
        } else {
            Some(&self.iri[self.positions.path_end + 1..self.positions.query_end])
        }
    }

    /// Returns the IRI fragment if it exists.
    ///
    /// ```
    /// use oxiri::IriRef;
    ///
    /// let iri = IriRef::parse("http://example.com/my/path?query=foo#frag")?;
    /// assert_eq!(iri.fragment(), Some("frag"));
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn fragment(&self) -> Option<&str> {
        if self.positions.query_end >= self.iri.len() {
            None
        } else {
            Some(&self.iri[self.positions.query_end + 1..])
        }
    }

    #[inline]
    fn convert_inner<U: From<T>>(self) -> IriRef<U> {
        IriRef {
            iri: self.iri.into(),
            positions: self.positions,
        }
    }
}

impl<Lft: PartialEq<Rhs>, Rhs> PartialEq<IriRef<Rhs>> for IriRef<Lft> {
    #[inline]
    fn eq(&self, other: &IriRef<Rhs>) -> bool {
        self.iri.eq(&other.iri)
    }
}

impl<T: PartialEq<str>> PartialEq<str> for IriRef<T> {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.iri.eq(other)
    }
}

impl<'a, T: PartialEq<&'a str>> PartialEq<&'a str> for IriRef<T> {
    #[inline]
    fn eq(&self, other: &&'a str) -> bool {
        self.iri.eq(other)
    }
}

impl<T: PartialEq<String>> PartialEq<String> for IriRef<T> {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        self.iri.eq(other)
    }
}

impl<'a, T: PartialEq<Cow<'a, str>>> PartialEq<Cow<'a, str>> for IriRef<T> {
    #[inline]
    fn eq(&self, other: &Cow<'a, str>) -> bool {
        self.iri.eq(other)
    }
}

impl<T: PartialEq<str>> PartialEq<IriRef<T>> for str {
    #[inline]
    fn eq(&self, other: &IriRef<T>) -> bool {
        other.iri.eq(self)
    }
}

impl<'a, T: PartialEq<&'a str>> PartialEq<IriRef<T>> for &'a str {
    #[inline]
    fn eq(&self, other: &IriRef<T>) -> bool {
        other.iri.eq(self)
    }
}

impl<T: PartialEq<String>> PartialEq<IriRef<T>> for String {
    #[inline]
    fn eq(&self, other: &IriRef<T>) -> bool {
        other.iri.eq(self)
    }
}

impl<'a, T: PartialEq<Cow<'a, str>>> PartialEq<IriRef<T>> for Cow<'a, str> {
    #[inline]
    fn eq(&self, other: &IriRef<T>) -> bool {
        other.iri.eq(self)
    }
}

impl<T: Eq> Eq for IriRef<T> {}

impl<T: Hash> Hash for IriRef<T> {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.iri.hash(state)
    }
}

impl<Lft: PartialOrd<Rhs>, Rhs> PartialOrd<IriRef<Rhs>> for IriRef<Lft> {
    #[inline]
    fn partial_cmp(&self, other: &IriRef<Rhs>) -> Option<Ordering> {
        self.iri.partial_cmp(&other.iri)
    }
}

impl<T: Ord> Ord for IriRef<T> {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.iri.cmp(&other.iri)
    }
}

impl<T: Deref<Target = str>> Deref for IriRef<T> {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        self.iri.deref()
    }
}

impl<T: AsRef<str>> AsRef<str> for IriRef<T> {
    #[inline]
    fn as_ref(&self) -> &str {
        self.iri.as_ref()
    }
}

impl<T: Borrow<str>> Borrow<str> for IriRef<T> {
    #[inline]
    fn borrow(&self) -> &str {
        self.iri.borrow()
    }
}

impl<T: fmt::Debug> fmt::Debug for IriRef<T> {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.iri.fmt(f)
    }
}

impl<T: fmt::Display> fmt::Display for IriRef<T> {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.iri.fmt(f)
    }
}

impl FromStr for IriRef<String> {
    type Err = IriParseError;

    #[inline]
    fn from_str(iri: &str) -> Result<Self, IriParseError> {
        IriRef::parse(iri).map(Self::from)
    }
}

impl<'a> From<IriRef<&'a str>> for IriRef<String> {
    #[inline]
    fn from(iri: IriRef<&'a str>) -> Self {
        iri.convert_inner()
    }
}

impl<'a> From<IriRef<Cow<'a, str>>> for IriRef<String> {
    #[inline]
    fn from(iri: IriRef<Cow<'a, str>>) -> Self {
        iri.convert_inner()
    }
}

impl From<IriRef<Box<str>>> for IriRef<String> {
    #[inline]
    fn from(iri: IriRef<Box<str>>) -> Self {
        iri.convert_inner()
    }
}

impl<'a> From<IriRef<&'a str>> for IriRef<Cow<'a, str>> {
    #[inline]
    fn from(iri: IriRef<&'a str>) -> Self {
        iri.convert_inner()
    }
}

impl From<IriRef<String>> for IriRef<Cow<'_, str>> {
    #[inline]
    fn from(iri: IriRef<String>) -> Self {
        iri.convert_inner()
    }
}

impl<'a> From<&'a IriRef<String>> for IriRef<&'a str> {
    #[inline]
    fn from(iri: &'a IriRef<String>) -> Self {
        iri.as_ref()
    }
}

impl<'a> From<&'a IriRef<Cow<'a, str>>> for IriRef<&'a str> {
    #[inline]
    fn from(iri: &'a IriRef<Cow<'a, str>>) -> Self {
        iri.as_ref()
    }
}

#[cfg(feature = "serde")]
impl<T: Serialize> Serialize for IriRef<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.iri.serialize(serializer)
    }
}

#[cfg(feature = "serde")]
impl<'de, T: Deref<Target = str> + Deserialize<'de>> Deserialize<'de> for IriRef<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;

        Self::parse(T::deserialize(deserializer)?).map_err(Error::custom)
    }
}

/// A [RFC 3987](https://www.ietf.org/rfc/rfc3987.html) IRI.
///
/// Instances of this type are guaranteed to be absolute,
/// unlike [`IriRef`].
///
/// ```
/// use oxiri::{Iri, IriRef};
/// use std::convert::TryFrom;
///
/// // Parse and validate base IRI
/// let base_iri = Iri::parse("http://foo.com/bar/baz")?;
///
/// // Validate and resolve relative IRI
/// let iri = base_iri.resolve(&IriRef::parse("bat#foo")?)?;
/// assert_eq!(iri.into_inner(), "http://foo.com/bar/bat#foo");
///
/// // Iri::parse will err on relative IRIs.
/// assert!(Iri::parse("../bar/baz").is_err());
///
/// // It is possible to build an Iri from an IriRef object
/// Iri::try_from(IriRef::parse("http://foo.com/bar")?)?;
/// # Result::<(), oxiri::IriParseError>::Ok(())
/// ```
#[derive(Clone, Copy)]
pub struct Iri<T>(IriRef<T>);

impl<T: Deref<Target = str>> Iri<T> {
    /// Parses and validates the IRI following the grammar from [RFC 3987](https://www.ietf.org/rfc/rfc3987.html).
    ///
    /// This operation keeps internally the `iri` parameter and does not allocate.
    ///
    /// Use [`parse_unchecked`](Self::parse_unchecked) if you already know the IRI is valid to get faster processing.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// Iri::parse("http://foo.com/bar/baz")?;
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    pub fn parse(iri: T) -> Result<Self, IriParseError> {
        let iri = Self::parse_unchecked(iri);
        validate_iri(&iri)?;
        Ok(iri)
    }

    /// Variant of [`parse`](Self::parse) that assumes that the IRI is valid to skip validation.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// Iri::parse_unchecked("http://foo.com/bar/baz");
    /// ```
    pub fn parse_unchecked(iri: T) -> Self {
        let positions = find_iri_positions(iri.as_ref());
        Self(IriRef { iri, positions })
    }

    /// Validates and resolved a relative IRI against the current IRI
    /// following [RFC 3986](https://www.ietf.org/rfc/rfc3986.html) relative URI resolution algorithm.
    ///
    /// Use [`resolve_unchecked`](Self::resolve_unchecked) if you already know the IRI is valid to get faster processing.
    ///
    /// ```
    /// use oxiri::{Iri, IriRef};
    ///
    /// let base_iri = Iri::parse("http://foo.com/bar/baz")?;
    /// let iri = base_iri.resolve(&IriRef::parse("bat#foo")?)?;
    /// assert_eq!(iri.into_inner(), "http://foo.com/bar/bat#foo");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    pub fn resolve<T2: Deref<Target = str>>(
        &self,
        reference: &IriRef<T2>,
    ) -> Result<Iri<String>, IriParseError> {
        Ok(Iri(self.0.resolve(reference)?))
    }

    /// Variant of [`resolve`](Self::resolve) that assumes that the IRI is valid to skip validation.
    ///
    /// ```
    /// use oxiri::{Iri, IriRef};
    ///
    /// let base_iri = Iri::parse_unchecked("http://foo.com/bar/baz");
    /// let iri = base_iri.resolve_unchecked(&IriRef::parse_unchecked("bat#foo"));
    /// assert_eq!(iri.into_inner(), "http://foo.com/bar/bat#foo");
    /// ```
    pub fn resolve_unchecked<T2: Deref<Target = str>>(
        &self,
        reference: &IriRef<T2>,
    ) -> Iri<String> {
        Iri(self.0.resolve_unchecked(reference))
    }

    /// Validates and resolved a relative IRI against the current IRI
    /// following [RFC 3986](https://www.ietf.org/rfc/rfc3986.html) relative URI resolution algorithm.
    ///
    /// It outputs the resolved IRI into `output_buffer` to avoid any memory allocation.
    ///
    /// Use [`resolve_into_unchecked`](Self::resolve_into_unchecked) if you already know the IRI is valid to get faster processing.
    ///
    /// ```
    /// use oxiri::{Iri, IriRef};
    ///
    /// let base_iri = Iri::parse("http://foo.com/bar/baz")?;
    /// let mut result = String::new();
    /// let iri = base_iri.resolve_into(&IriRef::parse("bat#foo")?, &mut result)?;
    /// assert_eq!(result, "http://foo.com/bar/bat#foo");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    pub fn resolve_into<T2: Deref<Target = str>>(
        &self,
        reference: &IriRef<T2>,
        output_buffer: &mut impl OutputBuffer,
    ) -> Result<(), IriParseError> {
        self.0.resolve_into(reference, output_buffer)
    }

    /// Variant of [`resolve_into`](Self::resolve_into) that assumes that the IRI is valid to skip validation.
    ///
    /// ```
    /// use oxiri::{Iri, IriRef};
    ///
    /// let base_iri = Iri::parse_unchecked("http://foo.com/bar/baz");
    /// let mut result = String::new();
    /// let iri = base_iri.resolve_into_unchecked(&IriRef::parse_unchecked("bat#foo"), &mut result);
    /// assert_eq!(result, "http://foo.com/bar/bat#foo");
    /// ```
    pub fn resolve_into_unchecked<T2: Deref<Target = str>>(
        &self,
        reference: &IriRef<T2>,
        output_buffer: &mut impl OutputBuffer,
    ) {
        self.0.resolve_into_unchecked(reference, output_buffer)
    }

    /// Returns an IRI that, when resolved against the current IRI returns `abs`.
    ///
    /// This function returns an error
    /// if is not possible to build a relative IRI that can resolve to the same IRI.
    /// For example, when the path contains `/../`.
    ///
    /// Note that the output of this function might change in minor releases.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// let base_iri = Iri::parse("http://foo.com/bar/baz")?;
    /// let iri = Iri::parse("http://foo.com/bar/bat#foo")?;
    /// let relative_iri = base_iri.relativize(&iri)?;
    /// assert_eq!(relative_iri, "bat#foo");
    /// # Result::<(), Box<dyn std::error::Error>>::Ok(())
    /// ```
    pub fn relativize<T2: Deref<Target = str>>(
        &self,
        abs: &Iri<T2>,
    ) -> Result<IriRef<String>, IriRelativizeError> {
        let abs_authority = abs.authority();
        let base_authority = self.authority();
        let abs_path = abs.path();
        let base_path = self.path();
        let abs_query = abs.query();
        let base_query = self.query();

        // Resolution removes dot segments from hierarchical paths.
        if has_dot_segment(abs_path) {
            return Err(IriRelativizeError {});
        }

        let positions = abs.0.positions;
        let (start, path_prefix) = if abs.scheme() != self.scheme()
            || abs_authority.is_none()
                && (base_authority.is_some()
                    || abs_path.is_empty()
                        && (!base_path.is_empty() || abs_query.is_none() && base_query.is_some()))
            // A colon in the first path segment could be read as a scheme delimiter.
            || find_scheme_end_for_iri_ref(abs_path.as_bytes()) != 0
        {
            (0, "")
        } else if abs_authority != base_authority
            // the resolution algorithm does not handle empty paths:
            || abs_path.is_empty() && (!base_path.is_empty() || base_query.is_some())
            // confusion with authority:
            || abs_path.starts_with("//")
        {
            (positions.scheme_end, "")
        } else if abs_path != base_path || abs_query.is_none() && base_query.is_some() {
            let shared_bytes = abs_path
                .bytes()
                .zip(base_path.bytes())
                .take_while(|(l, r)| l == r)
                .count();
            let shared_path_end =
                memrchr(b'/', &abs_path.as_bytes()[..shared_bytes]).map_or(0, |i| i + 1);
            let remaining_path = &abs_path[shared_path_end..];
            if remaining_path.starts_with('/')
                || base_path[shared_path_end..].contains('/')
                || remaining_path.contains(':')
            {
                if !abs_path.starts_with('/') && !base_path.is_empty() {
                    (0, "")
                } else {
                    (positions.authority_end, "")
                }
            } else if remaining_path.is_empty() {
                (positions.path_end, ".")
            } else {
                (positions.authority_end + shared_path_end, "")
            }
        } else if abs_query != base_query {
            (positions.path_end, "")
        } else {
            (positions.query_end, "")
        };

        let suffix = &abs.as_str()[start..];
        let mut iri = String::with_capacity(path_prefix.len() + suffix.len());
        iri.push_str(path_prefix);
        iri.push_str(suffix);
        Ok(IriRef {
            iri,
            positions: IriElementsPositions {
                scheme_end: positions.scheme_end.saturating_sub(start),
                authority_end: positions.authority_end.saturating_sub(start),
                path_end: positions.path_end.saturating_sub(start) + path_prefix.len(),
                query_end: positions.query_end.saturating_sub(start) + path_prefix.len(),
            },
        })
    }

    /// Returns an IRI borrowing this IRI's text
    #[inline]
    pub fn as_ref(&self) -> Iri<&str> {
        Iri(self.0.as_ref())
    }

    /// Returns the underlying IRI representation.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// let iri = Iri::parse("http://example.com/foo")?;
    /// assert_eq!(iri.as_str(), "http://example.com/foo");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Returns the underlying IRI representation.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// let iri = Iri::parse("http://example.com/foo")?;
    /// assert_eq!(iri.into_inner(), "http://example.com/foo");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn into_inner(self) -> T {
        self.0.into_inner()
    }

    /// Returns the IRI scheme.
    ///
    /// Beware: the scheme case is not normalized. Use case insensitive comparisons if you look for a specific scheme.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// let iri = Iri::parse("hTTp://example.com")?;
    /// assert_eq!(iri.scheme(), "hTTp");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn scheme(&self) -> &str {
        self.0.scheme().expect("The IRI should be absolute")
    }

    /// Returns the IRI authority if it exists.
    ///
    /// Beware: the host case is not normalized. Use case insensitive comparisons if you look for a specific host.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// let http = Iri::parse("http://foo:pass@example.com:80/my/path")?;
    /// assert_eq!(http.authority(), Some("foo:pass@example.com:80"));
    ///
    /// let mailto = Iri::parse("mailto:foo@bar.com")?;
    /// assert_eq!(mailto.authority(), None);
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn authority(&self) -> Option<&str> {
        self.0.authority()
    }

    /// Returns the IRI path.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// let http = Iri::parse("http://foo:pass@example.com:80/my/path?foo=bar")?;
    /// assert_eq!(http.path(), "/my/path");
    ///
    /// let mailto = Iri::parse("mailto:foo@bar.com")?;
    /// assert_eq!(mailto.path(), "foo@bar.com");
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn path(&self) -> &str {
        self.0.path()
    }

    /// Returns the IRI query if it exists.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// let iri = Iri::parse("http://example.com/my/path?query=foo#frag")?;
    /// assert_eq!(iri.query(), Some("query=foo"));
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn query(&self) -> Option<&str> {
        self.0.query()
    }

    /// Returns the IRI fragment if it exists.
    ///
    /// ```
    /// use oxiri::Iri;
    ///
    /// let iri = Iri::parse("http://example.com/my/path?query=foo#frag")?;
    /// assert_eq!(iri.fragment(), Some("frag"));
    /// # Result::<(), oxiri::IriParseError>::Ok(())
    /// ```
    #[inline]
    pub fn fragment(&self) -> Option<&str> {
        self.0.fragment()
    }
}

impl<Lft: PartialEq<Rhs>, Rhs> PartialEq<Iri<Rhs>> for Iri<Lft> {
    #[inline]
    fn eq(&self, other: &Iri<Rhs>) -> bool {
        self.0.eq(&other.0)
    }
}

impl<Lft: PartialEq<Rhs>, Rhs> PartialEq<IriRef<Rhs>> for Iri<Lft> {
    #[inline]
    fn eq(&self, other: &IriRef<Rhs>) -> bool {
        self.0.eq(other)
    }
}

impl<Lft: PartialEq<Rhs>, Rhs> PartialEq<Iri<Rhs>> for IriRef<Lft> {
    #[inline]
    fn eq(&self, other: &Iri<Rhs>) -> bool {
        self.eq(&other.0)
    }
}

impl<T: PartialEq<str>> PartialEq<str> for Iri<T> {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.0.eq(other)
    }
}

impl<'a, T: PartialEq<&'a str>> PartialEq<&'a str> for Iri<T> {
    #[inline]
    fn eq(&self, other: &&'a str) -> bool {
        self.0.eq(other)
    }
}

impl<T: PartialEq<String>> PartialEq<String> for Iri<T> {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        self.0.eq(other)
    }
}

impl<'a, T: PartialEq<Cow<'a, str>>> PartialEq<Cow<'a, str>> for Iri<T> {
    #[inline]
    fn eq(&self, other: &Cow<'a, str>) -> bool {
        self.0.eq(other)
    }
}

impl<T: PartialEq<str>> PartialEq<Iri<T>> for str {
    #[inline]
    fn eq(&self, other: &Iri<T>) -> bool {
        self.eq(&other.0)
    }
}

impl<'a, T: PartialEq<&'a str>> PartialEq<Iri<T>> for &'a str {
    #[inline]
    fn eq(&self, other: &Iri<T>) -> bool {
        self.eq(&other.0)
    }
}

impl<T: PartialEq<String>> PartialEq<Iri<T>> for String {
    #[inline]
    fn eq(&self, other: &Iri<T>) -> bool {
        self.eq(&other.0)
    }
}

impl<'a, T: PartialEq<Cow<'a, str>>> PartialEq<Iri<T>> for Cow<'a, str> {
    #[inline]
    fn eq(&self, other: &Iri<T>) -> bool {
        self.eq(&other.0)
    }
}

impl<T: Eq> Eq for Iri<T> {}

impl<T: Hash> Hash for Iri<T> {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state)
    }
}

impl<Lft: PartialOrd<Rhs>, Rhs> PartialOrd<Iri<Rhs>> for Iri<Lft> {
    #[inline]
    fn partial_cmp(&self, other: &Iri<Rhs>) -> Option<Ordering> {
        self.0.partial_cmp(&other.0)
    }
}

impl<Lft: PartialOrd<Rhs>, Rhs> PartialOrd<IriRef<Rhs>> for Iri<Lft> {
    #[inline]
    fn partial_cmp(&self, other: &IriRef<Rhs>) -> Option<Ordering> {
        self.0.partial_cmp(other)
    }
}

impl<Lft: PartialOrd<Rhs>, Rhs> PartialOrd<Iri<Rhs>> for IriRef<Lft> {
    #[inline]
    fn partial_cmp(&self, other: &Iri<Rhs>) -> Option<Ordering> {
        self.partial_cmp(&other.0)
    }
}

impl<T: Ord> Ord for Iri<T> {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

impl<T: Deref<Target = str>> Deref for Iri<T> {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        self.0.deref()
    }
}

impl<T: AsRef<str>> AsRef<str> for Iri<T> {
    #[inline]
    fn as_ref(&self) -> &str {
        self.0.as_ref()
    }
}

impl<T: Borrow<str>> Borrow<str> for Iri<T> {
    #[inline]
    fn borrow(&self) -> &str {
        self.0.borrow()
    }
}

impl<T: fmt::Debug> fmt::Debug for Iri<T> {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: fmt::Display> fmt::Display for Iri<T> {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for Iri<String> {
    type Err = IriParseError;

    #[inline]
    fn from_str(iri: &str) -> Result<Self, IriParseError> {
        Iri::parse(iri).map(Self::from)
    }
}

impl<'a> From<Iri<&'a str>> for Iri<String> {
    #[inline]
    fn from(iri: Iri<&'a str>) -> Self {
        Self(iri.0.into())
    }
}

impl<'a> From<Iri<Cow<'a, str>>> for Iri<String> {
    #[inline]
    fn from(iri: Iri<Cow<'a, str>>) -> Self {
        Self(iri.0.into())
    }
}

impl From<Iri<Box<str>>> for Iri<String> {
    #[inline]
    fn from(iri: Iri<Box<str>>) -> Self {
        Self(iri.0.into())
    }
}

impl<'a> From<Iri<&'a str>> for Iri<Cow<'a, str>> {
    #[inline]
    fn from(iri: Iri<&'a str>) -> Self {
        Self(iri.0.into())
    }
}

impl From<Iri<String>> for Iri<Cow<'_, str>> {
    #[inline]
    fn from(iri: Iri<String>) -> Self {
        Self(iri.0.into())
    }
}

impl<'a> From<&'a Iri<String>> for Iri<&'a str> {
    #[inline]
    fn from(iri: &'a Iri<String>) -> Self {
        iri.as_ref()
    }
}

impl<'a> From<&'a Iri<Cow<'a, str>>> for Iri<&'a str> {
    #[inline]
    fn from(iri: &'a Iri<Cow<'a, str>>) -> Self {
        iri.as_ref()
    }
}

impl<T: Deref<Target = str>> From<Iri<T>> for IriRef<T> {
    fn from(iri: Iri<T>) -> Self {
        iri.0
    }
}

impl<T: Deref<Target = str>> TryFrom<IriRef<T>> for Iri<T> {
    type Error = IriParseError;

    fn try_from(iri: IriRef<T>) -> Result<Self, IriParseError> {
        if iri.is_absolute() {
            Ok(Self(iri))
        } else {
            Err(IriParseErrorKind::NoScheme.into())
        }
    }
}

#[cfg(feature = "serde")]
impl<T: Serialize> Serialize for Iri<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

#[cfg(feature = "serde")]
impl<'de, T: Deref<Target = str> + Deserialize<'de>> Deserialize<'de> for Iri<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        IriRef::deserialize(deserializer)?
            .try_into()
            .map_err(Error::custom)
    }
}

/// An error raised during [`Iri`] or [`IriRef`] validation.
#[derive(Debug)]
pub struct IriParseError {
    kind: IriParseErrorKind,
}

impl fmt::Display for IriParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            IriParseErrorKind::NoScheme => write!(f, "No scheme found in an absolute IRI"),
            IriParseErrorKind::EmptyScheme => write!(f, "Empty schemes are not allowed"),
            IriParseErrorKind::InvalidSchemeCharacter(c) => {
                write!(f, "Invalid character '{c}' in scheme")
            }
            IriParseErrorKind::InvalidHostCharacter(c) => {
                write!(f, "Invalid character '{c}' in host")
            }
            IriParseErrorKind::UnmatchedHostBracket => {
                write!(f, "'[' bracket must be paired with a closing one in host")
            }
            IriParseErrorKind::InvalidHostIp(e) => write!(f, "Invalid host IP ({e})"),
            IriParseErrorKind::InvalidPortCharacter(c) => write!(f, "Invalid character '{c}'"),
            IriParseErrorKind::InvalidIriCodePoint(c) => {
                write!(f, "Invalid IRI code point '{c}'")
            }
            IriParseErrorKind::InvalidPercentEncoding(cs) => write!(
                f,
                "Invalid IRI percent encoding '{}'",
                cs.iter().flatten().cloned().collect::<String>()
            ),
            IriParseErrorKind::PathStartingWithTwoSlashes => {
                write!(f, "An IRI path is not allowed to start with //")
            }
            IriParseErrorKind::ResolvingDotSegmentsNonHierarchical => {
                write!(
                    f,
                    "Trying to resolve dot segments against a relative non hierarchical IRI path"
                )
            }
        }
    }
}

impl Error for IriParseError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        if let IriParseErrorKind::InvalidHostIp(e) = &self.kind {
            Some(e)
        } else {
            None
        }
    }
}

impl From<IriParseErrorKind> for IriParseError {
    fn from(kind: IriParseErrorKind) -> Self {
        Self { kind }
    }
}

#[derive(Debug)]
enum IriParseErrorKind {
    NoScheme,
    EmptyScheme,
    InvalidSchemeCharacter(char),
    UnmatchedHostBracket,
    InvalidHostCharacter(char),
    InvalidHostIp(AddrParseError),
    InvalidPortCharacter(char),
    InvalidIriCodePoint(char),
    InvalidPercentEncoding([Option<char>; 3]),
    PathStartingWithTwoSlashes,
    ResolvingDotSegmentsNonHierarchical,
}

/// An error raised when calling [`Iri::relativize`].
///
/// It can happen when it is not possible to build a relative IRI that can resolve to the same IRI.
/// For example, when the path contains `/../`.
#[derive(Debug)]
pub struct IriRelativizeError {}

impl fmt::Display for IriRelativizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "It is not possible to make this IRI relative because it contains `/..` or `/.`"
        )
    }
}

impl Error for IriRelativizeError {}

#[derive(Debug, Clone, Copy)]
struct IriElementsPositions {
    scheme_end: usize,
    authority_end: usize,
    path_end: usize,
    query_end: usize,
}

#[inline]
fn find_iri_positions(iri: &str) -> IriElementsPositions {
    let iri = iri.as_bytes();
    let scheme_end = iri
        .iter()
        .position(|c| *c == b':')
        .map_or(0, |position| position + 1);
    find_iri_positions_knowing_scheme_end(iri, scheme_end)
}

#[inline]
fn find_iri_positions_knowing_scheme_end(iri: &[u8], scheme_end: usize) -> IriElementsPositions {
    let path_end = memchr2(b'?', b'#', &iri[scheme_end..]).map_or(iri.len(), |l| scheme_end + l);
    let query_end = memchr(b'#', &iri[path_end..]).map_or(iri.len(), |l| path_end + l);
    let authority_end =
        if scheme_end + 2 <= path_end && iri[scheme_end] == b'/' && iri[scheme_end + 1] == b'/' {
            memchr(b'/', &iri[scheme_end + 2..path_end]).map_or(path_end, |l| scheme_end + 2 + l)
        } else {
            scheme_end
        };
    IriElementsPositions {
        scheme_end,
        authority_end,
        path_end,
        query_end,
    }
}

#[inline]
fn find_iri_ref_positions(iri: &str) -> IriElementsPositions {
    let iri = iri.as_bytes();
    match iri.first().copied() {
        Some(b'/') => {
            // starting with path
            find_iri_positions_knowing_scheme_end(iri, 0)
        }
        Some(b'?') => {
            // query + fragment only
            let query_end = memchr(b'#', &iri[1..]).map_or(iri.len(), |p| p + 1);
            IriElementsPositions {
                scheme_end: 0,
                authority_end: 0,
                path_end: 0,
                query_end,
            }
        }
        Some(b'#') | None => {
            // fragment only or empty
            IriElementsPositions {
                scheme_end: 0,
                authority_end: 0,
                path_end: 0,
                query_end: 0,
            }
        }
        _ => {
            // let's guess if we start with a scheme or a path
            // for that we need to find the first character that is ':', '?', '/' or '#' and see if it's ':'
            let scheme_end = find_scheme_end_for_iri_ref(iri);
            find_iri_positions_knowing_scheme_end(iri, scheme_end)
        }
    }
}

#[inline]
fn find_scheme_end_for_iri_ref(iri: &[u8]) -> usize {
    for (index, c) in iri.iter().copied().enumerate() {
        match c {
            b':' => return index + 1,
            b'?' | b'/' | b'#' => return 0,
            _ => (),
        }
    }
    0
}

#[inline]
fn has_dot_segment(path: &str) -> bool {
    let bytes = path.as_bytes();
    for dot_offset in memchr_iter(b'.', bytes) {
        if dot_offset == 0
            || bytes[dot_offset - 1] == b'/'
                && bytes.get(dot_offset + 1).is_none_or(|b| {
                    *b == b'/' || *b == b'.' && bytes.get(dot_offset + 2).is_none_or(|b| *b == b'/')
                })
        {
            return true;
        }
    }
    false
}

#[inline]
fn validate_iri<T: Deref<Target = str>>(iri: &Iri<T>) -> Result<(), IriParseError> {
    if !iri.0.is_absolute() {
        return Err(IriParseErrorKind::NoScheme.into());
    }
    validate_iri_ref(&iri.0)
}

#[inline]
fn validate_iri_ref<T: Deref<Target = str>>(iri: &IriRef<T>) -> Result<(), IriParseError> {
    if let Some(scheme) = iri.scheme() {
        validate_scheme(scheme)?;
    }
    if let Some(authority) = iri.authority() {
        validate_authority(authority)?;
    }
    validate_path(iri.path())?;
    if let Some(query) = iri.query() {
        validate_query(query)?;
    }
    if let Some(fragment) = iri.fragment() {
        validate_fragment(fragment)?;
    }
    Ok(())
}

#[inline]
fn validate_scheme(scheme: &str) -> Result<(), IriParseError> {
    const SCHEME_CHARACTER: [bool; 256] = {
        let mut allowed = [false; 256];
        set_alpha(&mut allowed);
        set_digit(&mut allowed);
        allowed[b'+' as usize] = true;
        allowed[b'-' as usize] = true;
        allowed[b'.' as usize] = true;
        allowed
    };

    let mut chars = scheme.bytes();
    let first = chars.next().ok_or(IriParseErrorKind::EmptyScheme)?;
    if !first.is_ascii_alphabetic() {
        return Err(IriParseErrorKind::InvalidSchemeCharacter(
            scheme.chars().next().unwrap_or_default(),
        )
        .into());
    }
    for c in &mut chars {
        if !SCHEME_CHARACTER[usize::from(c)] {
            return Err(IriParseErrorKind::InvalidSchemeCharacter(
                scheme[scheme.len() - chars.len() - 1..]
                    .chars()
                    .next()
                    .unwrap_or_default(),
            )
            .into());
        }
    }
    Ok(())
}

#[inline]
fn validate_authority(authority: &str) -> Result<(), IriParseError> {
    let mut remaining_authority = authority;
    if remaining_authority
        .bytes()
        .all(|c| UNRESERVED_SUB_DELIMS[usize::from(c)])
    {
        return Ok(()); // All bytes are ok
    }
    if let Some(username_index) = memchr(b'@', remaining_authority.as_bytes()) {
        let username = &remaining_authority[..username_index];
        remaining_authority = &remaining_authority[username_index + 1..];
        validate_code_point_or_echar(username, &UNRESERVED_SUB_DELIMS_OR_COLON, is_ucschar)?;
    }
    if let Some(remaining_authority) = remaining_authority.strip_prefix('[') {
        // IP v6 or vfuture
        let Some(end_of_ip_index) = memchr(b']', remaining_authority.as_bytes()) else {
            return Err(IriParseErrorKind::UnmatchedHostBracket.into());
        };
        validate_ip(&remaining_authority[..end_of_ip_index])?;
        let remaining_authority = &remaining_authority[end_of_ip_index + 1..];
        if !remaining_authority.is_empty() {
            let Some(port) = remaining_authority.strip_prefix(':') else {
                return Err(IriParseErrorKind::InvalidHostCharacter(
                    remaining_authority.chars().next().unwrap(),
                )
                .into());
            };
            validate_port(port)?;
        }
    } else {
        if let Some(port_index) = memchr(b':', remaining_authority.as_bytes()) {
            validate_port(&remaining_authority[port_index + 1..])?;
            remaining_authority = &remaining_authority[..port_index];
        }
        validate_code_point_or_echar(remaining_authority, &UNRESERVED_SUB_DELIMS, is_ucschar)?;
    }
    Ok(())
}

#[inline]
fn validate_ip(ip: &str) -> Result<(), IriParseError> {
    if let Some(ip) = ip.strip_prefix(['v', 'V']) {
        validate_ip_v_future(ip)
    } else if let Err(error) = Ipv6Addr::from_str(ip) {
        Err(IriParseErrorKind::InvalidHostIp(error).into())
    } else {
        Ok(())
    }
}

// IPvFuture      = "v" 1*HEXDIG "." 1*( unreserved / sub-delims / ":" )
#[inline]
fn validate_ip_v_future(ip: &str) -> Result<(), IriParseError> {
    let version_size = ip.bytes().take_while(|c| c.is_ascii_hexdigit()).count();
    if version_size == 0 {
        return Err(
            IriParseErrorKind::InvalidHostCharacter(ip.chars().next().unwrap_or_default()).into(),
        );
    }
    let ip = &ip[version_size..];
    let Some(ip) = ip.strip_prefix('.') else {
        return Err(
            IriParseErrorKind::InvalidHostCharacter(ip.chars().next().unwrap_or_default()).into(),
        );
    };
    if ip.is_empty() {
        return Err(IriParseErrorKind::InvalidHostCharacter(']').into());
    }
    for (index, c) in ip.bytes().enumerate() {
        if !UNRESERVED_SUB_DELIMS_OR_COLON[usize::from(c)] {
            return Err(IriParseErrorKind::InvalidHostCharacter(
                ip[index..].chars().next().unwrap(),
            )
            .into());
        }
    }

    Ok(())
}

#[inline]
fn validate_port(port: &str) -> Result<(), IriParseError> {
    for (index, c) in port.bytes().enumerate() {
        if !c.is_ascii_digit() {
            return Err(IriParseErrorKind::InvalidPortCharacter(
                port[index..].chars().next().unwrap(),
            )
            .into());
        }
    }
    Ok(())
}

#[inline]
fn validate_path(path: &str) -> Result<(), IriParseError> {
    validate_code_point_or_echar(path, &PCHAR_OR_SLASH, is_ucschar)
}

#[inline]
fn validate_query(query: &str) -> Result<(), IriParseError> {
    validate_code_point_or_echar(query, &PCHAR_OR_SLASH_OR_QUESTION_MARK, |c| {
        is_ucschar(c)
            || matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}')
    })
}

#[inline]
fn validate_fragment(fragment: &str) -> Result<(), IriParseError> {
    validate_code_point_or_echar(fragment, &PCHAR_OR_SLASH_OR_QUESTION_MARK, is_ucschar)
}

#[inline]
fn validate_code_point_or_echar(
    input: &str,
    ascii_validator: &[bool; 256],
    is_valid_non_ascii: impl Fn(char) -> bool,
) -> Result<(), IriParseError> {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            c if ascii_validator[usize::from(c)] => i += 1,
            b'%' => {
                if !(bytes.get(i + 1).is_some_and(|c| c.is_ascii_hexdigit())
                    && bytes.get(i + 2).is_some_and(|c| c.is_ascii_hexdigit()))
                {
                    let mut chars = input[i + 1..].chars();
                    let c1 = chars.next();
                    let c2 = chars.next();
                    return Err(
                        IriParseErrorKind::InvalidPercentEncoding([Some('%'), c1, c2]).into(),
                    );
                }
                i += 3;
            }
            0x80.. => {
                let c = input[i..].chars().next().unwrap();
                if !is_valid_non_ascii(c) {
                    return Err(IriParseErrorKind::InvalidIriCodePoint(c).into());
                }
                i += c.len_utf8();
            }
            c => {
                return Err(IriParseErrorKind::InvalidIriCodePoint(c.into()).into());
            }
        }
    }
    Ok(())
}

const fn set_alpha(allowed: &mut [bool; 256]) {
    let mut i = b'a';
    while i <= b'z' {
        allowed[i as usize] = true;
        i += 1;
    }
    let mut i = b'A';
    while i <= b'Z' {
        allowed[i as usize] = true;
        i += 1;
    }
}

const fn set_digit(allowed: &mut [bool; 256]) {
    let mut i = b'0';
    while i <= b'9' {
        allowed[i as usize] = true;
        i += 1;
    }
}

const fn set_unreserved(allowed: &mut [bool; 256]) {
    set_alpha(allowed);
    set_digit(allowed);
    allowed[b'-' as usize] = true;
    allowed[b'.' as usize] = true;
    allowed[b'_' as usize] = true;
    allowed[b'~' as usize] = true;
}

const fn set_sub_delims(allowed: &mut [bool; 256]) {
    allowed[b'!' as usize] = true;
    allowed[b'$' as usize] = true;
    allowed[b'&' as usize] = true;
    allowed[b'\'' as usize] = true;
    allowed[b'(' as usize] = true;
    allowed[b')' as usize] = true;
    allowed[b'*' as usize] = true;
    allowed[b'+' as usize] = true;
    allowed[b',' as usize] = true;
    allowed[b';' as usize] = true;
    allowed[b'=' as usize] = true;
}

const UNRESERVED_SUB_DELIMS: [bool; 256] = {
    let mut allowed = [false; 256];
    set_unreserved(&mut allowed);
    set_sub_delims(&mut allowed);
    allowed
};

const UNRESERVED_SUB_DELIMS_OR_COLON: [bool; 256] = {
    let mut allowed = UNRESERVED_SUB_DELIMS;
    allowed[b':' as usize] = true;
    allowed
};

const PCHAR_OR_SLASH: [bool; 256] = {
    let mut allowed = UNRESERVED_SUB_DELIMS_OR_COLON;
    allowed[b'@' as usize] = true;
    allowed[b'/' as usize] = true;
    allowed
};

const PCHAR_OR_SLASH_OR_QUESTION_MARK: [bool; 256] = {
    let mut allowed = PCHAR_OR_SLASH;
    allowed[b'?' as usize] = true;
    allowed
};

#[inline]
fn is_ucschar(c: char) -> bool {
    matches!(
        c,
        '\u{A0}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}'
        | '\u{FDF0}'..='\u{FFEF}'
        | '\u{10000}'..='\u{1FFFD}'
        | '\u{20000}'..='\u{2FFFD}'
        | '\u{30000}'..='\u{3FFFD}'
        | '\u{40000}'..='\u{4FFFD}'
        | '\u{50000}'..='\u{5FFFD}'
        | '\u{60000}'..='\u{6FFFD}'
        | '\u{70000}'..='\u{7FFFD}'
        | '\u{80000}'..='\u{8FFFD}'
        | '\u{90000}'..='\u{9FFFD}'
        | '\u{A0000}'..='\u{AFFFD}'
        | '\u{B0000}'..='\u{BFFFD}'
        | '\u{C0000}'..='\u{CFFFD}'
        | '\u{D0000}'..='\u{DFFFD}'
        | '\u{E1000}'..='\u{EFFFD}')
}

/// The buffer used as the output of [`Iri::resolve_into`] and [`IriRef::resolve_into`].
///
/// All its methods have the same semantic as [`String`]
pub trait OutputBuffer {
    fn as_str(&self) -> &str;
    fn push_str(&mut self, s: &str);
    fn reserve_exact(&mut self, additional: usize);
    fn truncate(&mut self, len: usize);
}

impl OutputBuffer for String {
    #[inline]
    fn as_str(&self) -> &str {
        self.as_str()
    }

    #[inline]
    fn push_str(&mut self, s: &str) {
        self.push_str(s);
    }

    #[inline]
    fn reserve_exact(&mut self, additional: usize) {
        self.reserve_exact(additional);
    }

    #[inline]
    fn truncate(&mut self, new_len: usize) {
        self.truncate(new_len);
    }
}

/// Implement relative resolution transform: https://datatracker.ietf.org/doc/html/rfc3986#section-5.2.2
#[inline(always)]
fn resolve<T1: Deref<Target = str>, T2: Deref<Target = str>>(
    base: &IriRef<T1>,
    relative: &IriRef<T2>,
    output_buffer: &mut impl OutputBuffer,
) -> (IriElementsPositions, Option<IriParseErrorKind>) {
    let mut error = None;
    let positions = if relative.positions.path_end > 0 {
        let (scheme_end, authority_end) = if relative.is_absolute() {
            let authority_end = relative.positions.authority_end;
            output_buffer.reserve_exact(relative.iri.len());
            output_buffer.push_str(&relative.iri[..authority_end]);
            write_path_without_dot_segments_to(
                relative.path(),
                output_buffer,
                authority_end,
                false,
            );
            (relative.positions.scheme_end, authority_end)
        } else if relative.positions.authority_end > 0 {
            let scheme_end = base.positions.scheme_end;
            let authority_end = scheme_end + relative.positions.authority_end;
            output_buffer.reserve_exact(scheme_end + relative.iri.len());
            output_buffer.push_str(&base.iri[..scheme_end]);
            output_buffer.push_str(&relative.iri[..relative.positions.authority_end]);
            write_path_without_dot_segments_to(
                relative.path(),
                output_buffer,
                authority_end,
                false,
            );
            (scheme_end, authority_end)
        } else {
            if relative.iri.starts_with('/') {
                output_buffer.reserve_exact(base.positions.authority_end + relative.iri.len());
                output_buffer.push_str(&base.iri[..base.positions.authority_end]);
                write_path_without_dot_segments_to(
                    &relative.iri[..relative.positions.path_end],
                    output_buffer,
                    base.positions.authority_end,
                    false,
                );
            } else if base.positions.authority_end > base.positions.scheme_end
                && base.positions.authority_end == base.positions.path_end
            {
                output_buffer.reserve_exact(
                    base.positions.authority_end
                        + 1
                        + (relative.iri.len() - relative.positions.authority_end),
                );
                output_buffer.push_str(&base.iri[..base.positions.authority_end]);
                write_path_without_dot_segments_to(
                    relative.path(),
                    output_buffer,
                    base.positions.authority_end,
                    true,
                );
            } else if let Some(last_slash_position) = memrchr(b'/', base.path().as_bytes()) {
                if base.positions.scheme_end == 0 && &base.path()[last_slash_position + 1..] == ".."
                {
                    // we don't support ".." when resolving against relative paths
                    error = Some(IriParseErrorKind::ResolvingDotSegmentsNonHierarchical);
                }
                output_buffer.reserve_exact(
                    base.positions.authority_end
                        + last_slash_position
                        + (relative.iri.len() - relative.positions.authority_end)
                        + 1,
                );
                output_buffer.push_str(&base.iri[..base.positions.authority_end]);
                write_path_without_dot_segments_to(
                    &base.path()[..last_slash_position + 1],
                    output_buffer,
                    base.positions.authority_end,
                    false,
                );
                let with_prefix_slash = if output_buffer.as_str().ends_with('/') {
                    output_buffer.truncate(output_buffer.as_str().len() - 1);
                    true
                } else {
                    false
                };
                write_path_without_dot_segments_to(
                    relative.path(),
                    output_buffer,
                    base.positions.authority_end,
                    with_prefix_slash,
                );
            } else {
                if base.positions.authority_end == 0
                    && (relative.path().split('/').any(|c| c == "..") || base.path() == "..")
                {
                    // we don't support ".." when resolving against relative paths
                    error = Some(IriParseErrorKind::ResolvingDotSegmentsNonHierarchical);
                }
                output_buffer.reserve_exact(
                    base.positions.authority_end
                        + (relative.iri.len() - relative.positions.authority_end),
                );
                output_buffer.push_str(&base.iri[..base.positions.authority_end]);
                write_path_without_dot_segments_to(
                    relative.path(),
                    output_buffer,
                    base.positions.authority_end,
                    false,
                );
            }
            (base.positions.scheme_end, base.positions.authority_end)
        };
        let path_end = output_buffer.as_str().len();
        output_buffer.push_str(&relative.iri[relative.positions.path_end..]);
        IriElementsPositions {
            scheme_end,
            authority_end,
            path_end,
            query_end: path_end + (relative.positions.query_end - relative.positions.path_end),
        }
    } else if relative.positions.query_end > 0 {
        output_buffer.reserve_exact(base.positions.path_end + relative.iri.len());
        output_buffer.push_str(&base.iri[..base.positions.path_end]);
        output_buffer.push_str(&relative.iri);
        IriElementsPositions {
            scheme_end: base.positions.scheme_end,
            authority_end: base.positions.authority_end,
            path_end: base.positions.path_end,
            query_end: base.positions.path_end + relative.positions.query_end,
        }
    } else {
        output_buffer.reserve_exact(base.positions.query_end + relative.iri.len());
        output_buffer.push_str(&base.iri[..base.positions.query_end]);
        output_buffer.push_str(&relative.iri);
        base.positions
    };
    // We validate that we have not converted a path into an authority
    if positions.scheme_end == positions.authority_end
        && output_buffer.as_str()[positions.authority_end..].starts_with("//")
    {
        error = Some(IriParseErrorKind::PathStartingWithTwoSlashes);
    }
    (positions, error)
}

/// Implement https://datatracker.ietf.org/doc/html/rfc3986#section-5.2.4
#[inline]
fn write_path_without_dot_segments_to(
    mut input: &str,
    output: &mut impl OutputBuffer,
    output_path_start: usize,
    with_prefix_slash: bool,
) {
    if output_path_start == 0
        && !output.as_str().bytes().next().map_or_else(
            || with_prefix_slash || input.starts_with('/'),
            |c| c == b'/',
        )
        || !has_dot_segment(input)
    {
        // We are resolving against a relative path, we don't try to remove dot segments
        if with_prefix_slash {
            output.push_str("/");
        }
        output.push_str(input);
        return;
    }
    if with_prefix_slash {
        if input.starts_with("./") {
            input = &input[1..];
        } else if input == "." {
            input = "/";
        } else if input.starts_with("../") {
            input = &input[2..];
            remove_last_segment(output, output_path_start);
        } else if input == ".." {
            input = "/";
            remove_last_segment(output, output_path_start);
        } else {
            output.push_str("/");
            let slash_index = memchr(b'/', input.as_bytes()).unwrap_or(input.len());
            output.push_str(&input[..slash_index]);
            input = &input[slash_index..];
        }
    }
    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("../") {
            input = rest;
        } else if let Some(rest) = input.strip_prefix("./") {
            input = rest;
        } else if input.starts_with("/./") {
            input = &input[2..];
        } else if input == "/." {
            input = "/";
        } else if input.starts_with("/../") {
            input = &input[3..];
            remove_last_segment(output, output_path_start);
        } else if input == "/.." {
            input = "/";
            remove_last_segment(output, output_path_start);
        } else if input == "." || input == ".." {
            input = "";
        } else {
            input = if let Some(rest) = input.strip_prefix('/') {
                output.push_str("/");
                rest
            } else {
                input
            };
            let slash_index = memchr(b'/', input.as_bytes()).unwrap_or(input.len());
            output.push_str(&input[..slash_index]);
            input = &input[slash_index..];
        }
    }
}

#[inline]
fn remove_last_segment(output: &mut impl OutputBuffer, output_path_start: usize) {
    let last_slash_position =
        memrchr(b'/', &output.as_str().as_bytes()[output_path_start..]).unwrap_or(0);
    output.truncate(output_path_start + last_slash_position);
}
