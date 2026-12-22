//! Who has a stream of the device when several clients are served side by side (USB and the network, API-21): each
//! byte of a UART, PD log or defmt log goes to one client, so a stream belongs to the client that opened it until
//! that client closes it or its link goes down. Everything else (properties, methods) is shared: the last write wins
//! and every client is told of a change.

/// The client `C` that has a stream open, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner<C>(Option<C>);

impl<C: Copy + PartialEq> Owner<C> {
    pub const fn new() -> Self {
        Owner(None)
    }

    pub fn get(&self) -> Option<C> {
        self.0
    }

    /// `client` may open, resume, read from or close the stream: nobody has it, or `client` itself.
    pub fn allows(&self, client: C) -> bool {
        self.0.is_none_or(|owner| owner == client)
    }

    /// After a request of `client`: `open` says whether the stream is open now. A stream opened by it is its own, a
    /// closed one is nobody's, and one another client has stays with that client.
    pub fn settle(&mut self, client: C, open: bool) {
        self.0 = match (open, self.0) {
            (false, _) => None,
            (true, None) => Some(client),
            (true, owner) => owner,
        };
    }

    /// The link of `client` went down: true when it had the stream, which is nobody's from now on.
    pub fn release(&mut self, client: C) -> bool {
        let had = self.0 == Some(client);
        if had {
            self.0 = None;
        }
        had
    }
}

impl<C: Copy + PartialEq> Default for Owner<C> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::Owner;

    #[test]
    fn a_stream_belongs_to_the_client_that_opened_it() {
        let mut o = Owner::new();
        assert!(o.allows('u') && o.allows('n'));
        o.settle('u', true);
        assert!(o.allows('u'));
        assert!(!o.allows('n'));
        // requests of the other client while it is open change nothing
        o.settle('n', true);
        assert_eq!(o.get(), Some('u'));
    }

    #[test]
    fn a_closed_stream_is_free_for_the_other_client() {
        let mut o = Owner::new();
        o.settle('u', true);
        o.settle('u', false);
        assert!(o.allows('n'));
        o.settle('n', true);
        assert_eq!(o.get(), Some('n'));
    }

    #[test]
    fn a_link_that_goes_down_frees_only_its_own_streams() {
        let mut o = Owner::new();
        o.settle('u', true);
        assert!(!o.release('n'));
        assert_eq!(o.get(), Some('u'));
        assert!(o.release('u'));
        assert_eq!(o.get(), None);
        assert!(!o.release('u'));
    }
}
