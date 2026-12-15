from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SnmpEventView")



@_attrs_define
class SnmpEventView:
    """ What an event type becomes.

        Attributes:
            event_type (str):
            becomes (str): `trap`, `raise_or_clear`, `generic` or `not_a_trap`.
            traps (list[str]):
            omit (list[str]): Fields left out of a generic notification's details.
            sent_by_default (bool): The default filter sends it.
            reason (None | str | Unset): Why it is never a trap.
     """

    event_type: str
    becomes: str
    traps: list[str]
    omit: list[str]
    sent_by_default: bool
    reason: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        event_type = self.event_type

        becomes = self.becomes

        traps = self.traps



        omit = self.omit



        sent_by_default = self.sent_by_default

        reason: None | str | Unset
        if isinstance(self.reason, Unset):
            reason = UNSET
        else:
            reason = self.reason


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "event_type": event_type,
            "becomes": becomes,
            "traps": traps,
            "omit": omit,
            "sent_by_default": sent_by_default,
        })
        if reason is not UNSET:
            field_dict["reason"] = reason

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        event_type = d.pop("event_type")

        becomes = d.pop("becomes")

        traps = cast(list[str], d.pop("traps"))


        omit = cast(list[str], d.pop("omit"))


        sent_by_default = d.pop("sent_by_default")

        def _parse_reason(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reason = _parse_reason(d.pop("reason", UNSET))


        snmp_event_view = cls(
            event_type=event_type,
            becomes=becomes,
            traps=traps,
            omit=omit,
            sent_by_default=sent_by_default,
            reason=reason,
        )


        snmp_event_view.additional_properties = d
        return snmp_event_view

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
