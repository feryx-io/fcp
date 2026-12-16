from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageSnmpDeliveryViewDataItem")



@_attrs_define
class PageSnmpDeliveryViewDataItem:
    """ One trap sent, answered, given up on or dropped.

        Attributes:
            at (str):
            trap (str):
            outcome (str): `sent`, `acknowledged`, `failed` or `dropped`.
            attempts (int):
            sender (str): The events server that sent it.
            event_type (None | str | Unset):
            alarm_id (None | str | Unset):
            error (None | str | Unset):
            destination_id (None | str | Unset): The destination it went to (only on the list across destinations).
            destination (None | str | Unset):
     """

    at: str
    trap: str
    outcome: str
    attempts: int
    sender: str
    event_type: None | str | Unset = UNSET
    alarm_id: None | str | Unset = UNSET
    error: None | str | Unset = UNSET
    destination_id: None | str | Unset = UNSET
    destination: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        at = self.at

        trap = self.trap

        outcome = self.outcome

        attempts = self.attempts

        sender = self.sender

        event_type: None | str | Unset
        if isinstance(self.event_type, Unset):
            event_type = UNSET
        else:
            event_type = self.event_type

        alarm_id: None | str | Unset
        if isinstance(self.alarm_id, Unset):
            alarm_id = UNSET
        else:
            alarm_id = self.alarm_id

        error: None | str | Unset
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error

        destination_id: None | str | Unset
        if isinstance(self.destination_id, Unset):
            destination_id = UNSET
        else:
            destination_id = self.destination_id

        destination: None | str | Unset
        if isinstance(self.destination, Unset):
            destination = UNSET
        else:
            destination = self.destination


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "at": at,
            "trap": trap,
            "outcome": outcome,
            "attempts": attempts,
            "sender": sender,
        })
        if event_type is not UNSET:
            field_dict["event_type"] = event_type
        if alarm_id is not UNSET:
            field_dict["alarm_id"] = alarm_id
        if error is not UNSET:
            field_dict["error"] = error
        if destination_id is not UNSET:
            field_dict["destination_id"] = destination_id
        if destination is not UNSET:
            field_dict["destination"] = destination

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        at = d.pop("at")

        trap = d.pop("trap")

        outcome = d.pop("outcome")

        attempts = d.pop("attempts")

        sender = d.pop("sender")

        def _parse_event_type(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        event_type = _parse_event_type(d.pop("event_type", UNSET))


        def _parse_alarm_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        alarm_id = _parse_alarm_id(d.pop("alarm_id", UNSET))


        def _parse_error(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        error = _parse_error(d.pop("error", UNSET))


        def _parse_destination_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        destination_id = _parse_destination_id(d.pop("destination_id", UNSET))


        def _parse_destination(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        destination = _parse_destination(d.pop("destination", UNSET))


        page_snmp_delivery_view_data_item = cls(
            at=at,
            trap=trap,
            outcome=outcome,
            attempts=attempts,
            sender=sender,
            event_type=event_type,
            alarm_id=alarm_id,
            error=error,
            destination_id=destination_id,
            destination=destination,
        )


        page_snmp_delivery_view_data_item.additional_properties = d
        return page_snmp_delivery_view_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
