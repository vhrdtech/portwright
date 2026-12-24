//! No pin events: no pin of a bank ever leaves analog mode here.

use portwright_board::pin_events::{Sources, Taken};

pub struct LineTaken;

pub enum Next {
    #[expect(dead_code, reason = "the server's side of it is the release's")]
    Send(Taken),
    #[expect(dead_code, reason = "the server's side of it is the release's")]
    Idle,
    Ended,
}

pub fn open(_index: usize, _sources: Sources) -> Result<(), LineTaken> {
    Err(LineTaken)
}

pub fn close(_index: usize) {}

pub fn take(_index: usize) -> Next {
    Next::Ended
}
