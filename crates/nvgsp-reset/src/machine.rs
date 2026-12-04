//! The ported driver object: state plus the eight hardware boundaries.
//!
//! `Machine` is the analogue of `NVGspControl` for the reset/S3 paths only. It
//! owns no memory, performs no I/O and never sleeps by itself: every effect goes
//! through [`crate::hw`].

use crate::hw::{Booter, Clock, Gpu, Mmio, Pcie, Properties, Rpc, VramStore};
use crate::state::{Nvram, State};

/// One driver instance, for the duration of one call.
pub struct Machine<'a> {
    pub state: &'a mut State,
    pub nvram: &'a Nvram,
    pub mmio: &'a mut dyn Mmio,
    pub rpc: &'a mut dyn Rpc,
    pub vram: &'a mut dyn VramStore,
    pub booter: &'a mut dyn Booter,
    pub pcie: &'a mut dyn Pcie,
    pub gpu: &'a mut dyn Gpu,
    pub clock: &'a mut dyn Clock,
    pub props: &'a mut dyn Properties,
}

impl Machine<'_> {
    /// `ownChannelAuto()` (`:3117-3138`).
    ///
    /// The C++ keeps `on` in a function-static that survives `stop()`; the port
    /// keeps it in [`State`] instead, so a "new driver instance" starts at
    /// `None` again. The first call publishes
    /// `NVGspControl-ownchannel-auto` and every later call does not, which is
    /// observable in the property log.
    pub fn own_channel_auto(&mut self) -> bool {
        if self.state.ownchannel_auto.is_none() {
            let on = self.nvram.ownchannel;
            self.state.ownchannel_auto = Some(on);
            self.props.set_bool("NVGspControl-ownchannel-auto", on);
        }
        self.state.ownchannel_auto == Some(true) && self.state.private_channel_generation_allowed()
    }
}
