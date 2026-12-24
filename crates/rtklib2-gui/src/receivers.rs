//! The receivers of the program. Data, connection and calculation of one receiver are
//! one value; the program holds a list of them, and one of them is selected.

use crate::live_spp::SppSwitch;
use crate::model::Model;
use crate::session::SessionHandle;

/// The number of an entry of the list. A counter gives it, so that it is never used
/// twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ReceiverId(u64);

/// One receiver: what the program knows of it and the connection to it.
pub(crate) struct Receiver {
    id: ReceiverId,
    /// The data of the connection.
    pub(crate) model: Model,
    /// The connection; `None` while no port is open.
    pub(crate) session: Option<SessionHandle>,
    /// The switch "rtklib2 SPP". It stays across connections.
    pub(crate) spp_switch: SppSwitch,
}

impl Receiver {
    fn new(id: ReceiverId) -> Receiver {
        Receiver {
            id,
            model: Model::new(),
            session: None,
            spp_switch: SppSwitch::new(),
        }
    }
}

/// The list of receivers. There is always one entry, and one is selected.
pub(crate) struct Receivers {
    list: Vec<Receiver>,
    selected: ReceiverId,
    next: u64,
}

impl Receivers {
    /// One entry, selected.
    pub(crate) fn new() -> Receivers {
        let mut receivers = Receivers {
            list: Vec::new(),
            selected: ReceiverId(0),
            next: 0,
        };
        receivers.selected = receivers.add();
        receivers
    }

    /// Adds an entry at the end and gives its id. The selection stays.
    fn add(&mut self) -> ReceiverId {
        let id = ReceiverId(self.next);
        self.next += 1;
        self.list.push(Receiver::new(id));
        id
    }

    /// The place of the selected entry.
    fn selected_place(&self) -> usize {
        let place = self.list.iter().position(|one| one.id == self.selected);
        place.unwrap_or(0)
    }

    /// The selected entry.
    pub(crate) fn selected(&self) -> &Receiver {
        &self.list[self.selected_place()]
    }

    /// The selected entry, to change it.
    pub(crate) fn selected_mut(&mut self) -> &mut Receiver {
        let place = self.selected_place();
        &mut self.list[place]
    }
}
