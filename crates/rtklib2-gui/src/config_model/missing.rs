//! Keys that a receiver does not have. One unknown key makes the receiver refuse a
//! whole poll (UBX-22008968 R01, 3.10.25), so a refused poll of RAM is cut in halves
//! until the unknown keys are alone. Only polls go out.

use rtklib2_formats::ubx::cfg::{KeyId, Layer};

use super::{Column, ConfigModel, ReadPurpose, column_index, screen_keys};
use crate::session::{ReadRequest, Request, Tag, TagIssuer};

impl ConfigModel {
    /// The keys of the view without those that the receiver does not know.
    pub(super) fn known_keys(&self) -> Vec<KeyId> {
        let mut known = screen_keys();
        known.retain(|id| !self.unknown.contains(id));
        known
    }

    /// Takes a refused poll of RAM. A single key is unknown; more keys are polled
    /// again in two halves. Returns the polls.
    pub(super) fn split_refused(
        &mut self,
        tags: &mut TagIssuer,
        asked: &[KeyId],
    ) -> Vec<(Tag, Request)> {
        if asked.len() < 2 {
            self.unknown.extend(asked);
            return Vec::new();
        }
        asked
            .chunks(asked.len().div_ceil(2))
            .map(|half| self.poll(tags, Layer::Ram, half, ReadPurpose::Column))
            .collect()
    }

    /// Reads once more, with the known keys, each other layer that was refused while
    /// the list held an unknown key.
    pub(super) fn reread_refused(&mut self, tags: &mut TagIssuer) -> Vec<(Tag, Request)> {
        let mut requests = Vec::new();
        if self.unknown.is_empty() || !self.has_ram_read() || self.known_keys().is_empty() {
            return requests;
        }
        for layer in [Layer::Bbr, Layer::Flash, Layer::Default] {
            let Some(index) = column_index(layer) else {
                continue;
            };
            if self.columns[index] == Column::PollRejected && !self.reread[index] {
                self.reread[index] = true;
                requests.extend(self.start_column_read(tags, layer, &self.known_keys()));
            }
        }
        requests
    }

    /// One poll of `keys` in `layer`.
    pub(super) fn poll(
        &mut self,
        tags: &mut TagIssuer,
        layer: Layer,
        keys: &[KeyId],
        purpose: ReadPurpose,
    ) -> (Tag, Request) {
        let tag = tags.issue();
        let keys = keys.to_vec();
        let job = super::Job::Read {
            layer,
            keys: keys.clone(),
            purpose,
        };
        self.jobs.insert(tag, job);
        (tag, Request::Read(ReadRequest { layer, keys }))
    }
}
