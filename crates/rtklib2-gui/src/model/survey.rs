//! The output of the survey progress (NAV-SVIN). The program turns it on, in RAM
//! only, while the view Configuration shows the card of a base that measures its
//! point, and off again after that. An output that was on before stays on.

use rtklib2_formats::ubx::cfg::{AckOutcome, Layer, ValGetResult, keys};

use super::Model;
use crate::config_base::SURVEY;
use crate::session::{MessageSet, ReadRequest, Request, RequestOutcome, RequestReport, Tag};

/// What the program knows of the output and what it did to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Output {
    #[default]
    Unasked,
    /// The value of the receiver is asked for.
    Asking(Tag),
    /// The program turned it on, so it turns it off.
    TurnedOn,
    /// It was on before, or its value did not come: the program leaves it alone.
    LeftAlone,
}

/// The card of the survey and the output that goes with it.
#[derive(Debug, Default)]
pub(super) struct SurveyOutput {
    /// The card was drawn since the last look.
    drawn: bool,
    /// The card was there at the last look.
    wanted: bool,
    output: Output,
}

impl Model {
    /// The view Configuration was drawn. It counts when its card shows a survey.
    pub(crate) fn note_configuration_drawn(&mut self) {
        self.survey.drawn |= self.config.mode() == Some(SURVEY);
    }

    /// One look between two frames: the request that the card asks for, when it
    /// came or went.
    pub(crate) fn follow_survey_card(&mut self) -> Option<(Tag, Request)> {
        self.survey.wanted = std::mem::take(&mut self.survey.drawn) && self.connected;
        match (self.survey.output, self.survey.wanted) {
            (Output::Unasked, true) => {
                let tag = self.issue_tag();
                self.survey.output = Output::Asking(tag);
                let read = ReadRequest {
                    layer: Layer::Ram,
                    keys: vec![keys::MSGOUT_UBX_NAV_SVIN_USB.id],
                };
                Some((tag, Request::Read(read)))
            }
            (Output::TurnedOn, false) => {
                self.survey.output = Output::Unasked;
                Some(self.survey_write(Request::MessagesOff(MessageSet::Survey)))
            }
            (Output::LeftAlone, false) => {
                self.survey.output = Output::Unasked;
                None
            }
            _ => None,
        }
    }

    fn survey_write(&mut self, request: Request) -> (Tag, Request) {
        let tag = self.issue_tag();
        self.note_request(tag, &request);
        (tag, request)
    }

    /// Takes the report of the read of the output. `false` for any other report.
    pub(super) fn on_survey_read(&mut self, report: &RequestReport) -> bool {
        if self.survey.output != Output::Asking(report.tag) {
            return false;
        }
        let was_off = match &report.outcome {
            RequestOutcome::Read(ValGetResult {
                answer: Some(answer),
                outcome: AckOutcome::Acked,
            }) => answer
                .items
                .iter()
                .any(|(id, raw)| *id == keys::MSGOUT_UBX_NAV_SVIN_USB.id && raw.bits() == 0),
            _ => false,
        };
        self.survey.output = match (self.survey.wanted, was_off) {
            (false, _) => Output::Unasked,
            (true, false) => Output::LeftAlone,
            (true, true) => {
                let request = self.survey_write(Request::MessagesOn(MessageSet::Survey));
                self.outbox.push(request);
                Output::TurnedOn
            }
        };
        true
    }
}
