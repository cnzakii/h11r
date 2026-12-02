//! Message framing and the decoder state that follows it.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Framing {
    Fixed(u64),
    Chunked,
    CloseDelimited,
}

impl Framing {
    /// The body length, when it is known before the body is read.
    pub(crate) const fn length(self) -> Option<u64> {
        match self {
            Self::Fixed(length) => Some(length),
            Self::Chunked | Self::CloseDelimited => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Chunk {
    Size { scanned: usize },
    Data { remaining: u64, first: bool },
    DataEnd,
    Trailers,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Reader {
    #[default]
    Head,
    Fixed(u64),
    Chunked(Chunk),
    CloseDelimited,
}

pub(crate) fn reader(framing: Framing) -> Reader {
    match framing {
        Framing::Fixed(size) => Reader::Fixed(size),
        Framing::Chunked => Reader::Chunked(Chunk::Size { scanned: 0 }),
        Framing::CloseDelimited => Reader::CloseDelimited,
    }
}
