from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.queue_hours import QueueHours
  from ..models.queue_options_agent_priorities import QueueOptionsAgentPriorities
  from ..models.queue_options_agent_skills import QueueOptionsAgentSkills
  from ..models.queue_options_agent_weights import QueueOptionsAgentWeights
  from ..models.queue_options_dtmf_exit_options import QueueOptionsDtmfExitOptions





T = TypeVar("T", bound="QueueOptions")



@_attrs_define
class QueueOptions:
    """ What a queue does beyond its name, number, strategy and agents: the
    fields a node's `[queue.queues.*]` always had, kept with the queue in
    the table since C9b (`docs/CONFIGURATION_IN_DATABASE.md`). Every field
    has the file's default, so `{}` is a queue as it always ran.

        Attributes:
            display_name (None | str | Unset): What the queue is called on screens and in announcements; unset,
                its name.
            overflow_destinations (list[str] | Unset): Where an overflowing caller is sent, tried in order after
                `overflow_destination` (`queue:<name>`, `voicemail:<box>`, an
                extension or a SIP URI).
            announce_eta (bool | Unset): Announce the estimated wait with the position. Default: False.
            agent_skills (QueueOptionsAgentSkills | Unset): Each static agent's skills, by extension.
            dtmf_exit_options (QueueOptionsDtmfExitOptions | Unset): A digit a waiting caller presses to leave, and where it
                takes them.
            callback_digit (None | str | Unset): The digit that asks for a callback, with `callback_enabled`.
            callback_max_attempts (int | Unset): Callback attempts before giving up; 0 is no limit. Default: 3.
            callback_retry_delay_secs (int | Unset): Seconds between callback attempts. Default: 60.
            agent_priorities (QueueOptionsAgentPriorities | Unset): An agent's priority in this queue, by agent (lower
                first).
            agent_weights (QueueOptionsAgentWeights | Unset): An agent's weight for the `weighted` strategy, by agent.
            priority_escalation_secs (int | Unset): Seconds after which a waiting call's priority rises by one; 0 never.
                Default: 0.
            hours (list[QueueHours] | Unset): The weekly windows the queue is open in, by `timezone`; empty is
                always (a tenant's `schedule_id` is checked before the queue).
            closed_destination (None | str | Unset): Where a caller goes outside `hours`; unset, the overflow.
            entry_prompt (None | str | Unset): A prompt file played as a caller enters, under the node's
                `[queue] queue_audio_dir`.
            connect_prompt (None | str | Unset): A prompt file played to the caller when an agent answers.
            recording_format (str | Unset): `wav` or `opus`, with `record_calls`. Default: 'wav'.
            sla_warning_threshold_pct (float | Unset): The service level, in per cent, under which a warning is raised; 0
                raises none. Default: 0.0.
            announcement_language (None | str | Unset): The announcements' language (`en` when unset or missing).
            campaign_enabled (bool | Unset): Dial out for the queue's agents (a progressive or predictive
                campaign). Default: False.
            campaign_dial_ratio (float | Unset): Calls placed per available agent: 1 progressive, more predictive. Default:
                1.0.
            campaign_abandon_timeout_secs (int | Unset): Seconds an answered campaign call waits for an agent. Default: 30.
     """

    display_name: None | str | Unset = UNSET
    overflow_destinations: list[str] | Unset = UNSET
    announce_eta: bool | Unset = False
    agent_skills: QueueOptionsAgentSkills | Unset = UNSET
    dtmf_exit_options: QueueOptionsDtmfExitOptions | Unset = UNSET
    callback_digit: None | str | Unset = UNSET
    callback_max_attempts: int | Unset = 3
    callback_retry_delay_secs: int | Unset = 60
    agent_priorities: QueueOptionsAgentPriorities | Unset = UNSET
    agent_weights: QueueOptionsAgentWeights | Unset = UNSET
    priority_escalation_secs: int | Unset = 0
    hours: list[QueueHours] | Unset = UNSET
    closed_destination: None | str | Unset = UNSET
    entry_prompt: None | str | Unset = UNSET
    connect_prompt: None | str | Unset = UNSET
    recording_format: str | Unset = 'wav'
    sla_warning_threshold_pct: float | Unset = 0.0
    announcement_language: None | str | Unset = UNSET
    campaign_enabled: bool | Unset = False
    campaign_dial_ratio: float | Unset = 1.0
    campaign_abandon_timeout_secs: int | Unset = 30





    def to_dict(self) -> dict[str, Any]:
        from ..models.queue_hours import QueueHours # noqa: PLC0415
        from ..models.queue_options_agent_priorities import QueueOptionsAgentPriorities # noqa: PLC0415
        from ..models.queue_options_agent_skills import QueueOptionsAgentSkills # noqa: PLC0415
        from ..models.queue_options_agent_weights import QueueOptionsAgentWeights # noqa: PLC0415
        from ..models.queue_options_dtmf_exit_options import QueueOptionsDtmfExitOptions # noqa: PLC0415
        display_name: None | str | Unset
        if isinstance(self.display_name, Unset):
            display_name = UNSET
        else:
            display_name = self.display_name

        overflow_destinations: list[str] | Unset = UNSET
        if not isinstance(self.overflow_destinations, Unset):
            overflow_destinations = self.overflow_destinations



        announce_eta = self.announce_eta

        agent_skills: dict[str, Any] | Unset = UNSET
        if not isinstance(self.agent_skills, Unset):
            agent_skills = self.agent_skills.to_dict()

        dtmf_exit_options: dict[str, Any] | Unset = UNSET
        if not isinstance(self.dtmf_exit_options, Unset):
            dtmf_exit_options = self.dtmf_exit_options.to_dict()

        callback_digit: None | str | Unset
        if isinstance(self.callback_digit, Unset):
            callback_digit = UNSET
        else:
            callback_digit = self.callback_digit

        callback_max_attempts = self.callback_max_attempts

        callback_retry_delay_secs = self.callback_retry_delay_secs

        agent_priorities: dict[str, Any] | Unset = UNSET
        if not isinstance(self.agent_priorities, Unset):
            agent_priorities = self.agent_priorities.to_dict()

        agent_weights: dict[str, Any] | Unset = UNSET
        if not isinstance(self.agent_weights, Unset):
            agent_weights = self.agent_weights.to_dict()

        priority_escalation_secs = self.priority_escalation_secs

        hours: list[dict[str, Any]] | Unset = UNSET
        if not isinstance(self.hours, Unset):
            hours = []
            for hours_item_data in self.hours:
                hours_item = hours_item_data.to_dict()
                hours.append(hours_item)



        closed_destination: None | str | Unset
        if isinstance(self.closed_destination, Unset):
            closed_destination = UNSET
        else:
            closed_destination = self.closed_destination

        entry_prompt: None | str | Unset
        if isinstance(self.entry_prompt, Unset):
            entry_prompt = UNSET
        else:
            entry_prompt = self.entry_prompt

        connect_prompt: None | str | Unset
        if isinstance(self.connect_prompt, Unset):
            connect_prompt = UNSET
        else:
            connect_prompt = self.connect_prompt

        recording_format = self.recording_format

        sla_warning_threshold_pct = self.sla_warning_threshold_pct

        announcement_language: None | str | Unset
        if isinstance(self.announcement_language, Unset):
            announcement_language = UNSET
        else:
            announcement_language = self.announcement_language

        campaign_enabled = self.campaign_enabled

        campaign_dial_ratio = self.campaign_dial_ratio

        campaign_abandon_timeout_secs = self.campaign_abandon_timeout_secs


        field_dict: dict[str, Any] = {}

        field_dict.update({
        })
        if display_name is not UNSET:
            field_dict["display_name"] = display_name
        if overflow_destinations is not UNSET:
            field_dict["overflow_destinations"] = overflow_destinations
        if announce_eta is not UNSET:
            field_dict["announce_eta"] = announce_eta
        if agent_skills is not UNSET:
            field_dict["agent_skills"] = agent_skills
        if dtmf_exit_options is not UNSET:
            field_dict["dtmf_exit_options"] = dtmf_exit_options
        if callback_digit is not UNSET:
            field_dict["callback_digit"] = callback_digit
        if callback_max_attempts is not UNSET:
            field_dict["callback_max_attempts"] = callback_max_attempts
        if callback_retry_delay_secs is not UNSET:
            field_dict["callback_retry_delay_secs"] = callback_retry_delay_secs
        if agent_priorities is not UNSET:
            field_dict["agent_priorities"] = agent_priorities
        if agent_weights is not UNSET:
            field_dict["agent_weights"] = agent_weights
        if priority_escalation_secs is not UNSET:
            field_dict["priority_escalation_secs"] = priority_escalation_secs
        if hours is not UNSET:
            field_dict["hours"] = hours
        if closed_destination is not UNSET:
            field_dict["closed_destination"] = closed_destination
        if entry_prompt is not UNSET:
            field_dict["entry_prompt"] = entry_prompt
        if connect_prompt is not UNSET:
            field_dict["connect_prompt"] = connect_prompt
        if recording_format is not UNSET:
            field_dict["recording_format"] = recording_format
        if sla_warning_threshold_pct is not UNSET:
            field_dict["sla_warning_threshold_pct"] = sla_warning_threshold_pct
        if announcement_language is not UNSET:
            field_dict["announcement_language"] = announcement_language
        if campaign_enabled is not UNSET:
            field_dict["campaign_enabled"] = campaign_enabled
        if campaign_dial_ratio is not UNSET:
            field_dict["campaign_dial_ratio"] = campaign_dial_ratio
        if campaign_abandon_timeout_secs is not UNSET:
            field_dict["campaign_abandon_timeout_secs"] = campaign_abandon_timeout_secs

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.queue_hours import QueueHours # noqa: PLC0415
        from ..models.queue_options_agent_priorities import QueueOptionsAgentPriorities # noqa: PLC0415
        from ..models.queue_options_agent_skills import QueueOptionsAgentSkills # noqa: PLC0415
        from ..models.queue_options_agent_weights import QueueOptionsAgentWeights # noqa: PLC0415
        from ..models.queue_options_dtmf_exit_options import QueueOptionsDtmfExitOptions # noqa: PLC0415
        d = dict(src_dict)
        def _parse_display_name(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        display_name = _parse_display_name(d.pop("display_name", UNSET))


        overflow_destinations = cast(list[str], d.pop("overflow_destinations", UNSET))


        announce_eta = d.pop("announce_eta", UNSET)

        _agent_skills = d.pop("agent_skills", UNSET)
        agent_skills: QueueOptionsAgentSkills | Unset
        if isinstance(_agent_skills,  Unset):
            agent_skills = UNSET
        else:
            agent_skills = QueueOptionsAgentSkills.from_dict(_agent_skills)




        _dtmf_exit_options = d.pop("dtmf_exit_options", UNSET)
        dtmf_exit_options: QueueOptionsDtmfExitOptions | Unset
        if isinstance(_dtmf_exit_options,  Unset):
            dtmf_exit_options = UNSET
        else:
            dtmf_exit_options = QueueOptionsDtmfExitOptions.from_dict(_dtmf_exit_options)




        def _parse_callback_digit(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        callback_digit = _parse_callback_digit(d.pop("callback_digit", UNSET))


        callback_max_attempts = d.pop("callback_max_attempts", UNSET)

        callback_retry_delay_secs = d.pop("callback_retry_delay_secs", UNSET)

        _agent_priorities = d.pop("agent_priorities", UNSET)
        agent_priorities: QueueOptionsAgentPriorities | Unset
        if isinstance(_agent_priorities,  Unset):
            agent_priorities = UNSET
        else:
            agent_priorities = QueueOptionsAgentPriorities.from_dict(_agent_priorities)




        _agent_weights = d.pop("agent_weights", UNSET)
        agent_weights: QueueOptionsAgentWeights | Unset
        if isinstance(_agent_weights,  Unset):
            agent_weights = UNSET
        else:
            agent_weights = QueueOptionsAgentWeights.from_dict(_agent_weights)




        priority_escalation_secs = d.pop("priority_escalation_secs", UNSET)

        _hours = d.pop("hours", UNSET)
        hours: list[QueueHours] | Unset = UNSET
        if _hours is not UNSET:
            hours = []
            for hours_item_data in _hours:
                hours_item = QueueHours.from_dict(hours_item_data)



                hours.append(hours_item)


        def _parse_closed_destination(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        closed_destination = _parse_closed_destination(d.pop("closed_destination", UNSET))


        def _parse_entry_prompt(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        entry_prompt = _parse_entry_prompt(d.pop("entry_prompt", UNSET))


        def _parse_connect_prompt(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        connect_prompt = _parse_connect_prompt(d.pop("connect_prompt", UNSET))


        recording_format = d.pop("recording_format", UNSET)

        sla_warning_threshold_pct = d.pop("sla_warning_threshold_pct", UNSET)

        def _parse_announcement_language(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        announcement_language = _parse_announcement_language(d.pop("announcement_language", UNSET))


        campaign_enabled = d.pop("campaign_enabled", UNSET)

        campaign_dial_ratio = d.pop("campaign_dial_ratio", UNSET)

        campaign_abandon_timeout_secs = d.pop("campaign_abandon_timeout_secs", UNSET)

        queue_options = cls(
            display_name=display_name,
            overflow_destinations=overflow_destinations,
            announce_eta=announce_eta,
            agent_skills=agent_skills,
            dtmf_exit_options=dtmf_exit_options,
            callback_digit=callback_digit,
            callback_max_attempts=callback_max_attempts,
            callback_retry_delay_secs=callback_retry_delay_secs,
            agent_priorities=agent_priorities,
            agent_weights=agent_weights,
            priority_escalation_secs=priority_escalation_secs,
            hours=hours,
            closed_destination=closed_destination,
            entry_prompt=entry_prompt,
            connect_prompt=connect_prompt,
            recording_format=recording_format,
            sla_warning_threshold_pct=sla_warning_threshold_pct,
            announcement_language=announcement_language,
            campaign_enabled=campaign_enabled,
            campaign_dial_ratio=campaign_dial_ratio,
            campaign_abandon_timeout_secs=campaign_abandon_timeout_secs,
        )

        return queue_options

