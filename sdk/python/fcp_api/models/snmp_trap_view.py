from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast






T = TypeVar("T", bound="SnmpTrapView")



@_attrs_define
class SnmpTrapView:
    """ A trap in the catalog.

        Attributes:
            name (str):
            oid (str): Dotted, without a leading dot.
            family (str): `system`, `telephony` or `service`.
            kind (str): `notification`, `raise` or `clear`.
            clears (list[str]): What a clear clears.
            severity (str):
            probable_cause (str):
            sender (str): `emitter`, `node` or `watchdog`.
            objects (list[str]):
            events (list[str]): The event types it comes from.
            description (str):
     """

    name: str
    oid: str
    family: str
    kind: str
    clears: list[str]
    severity: str
    probable_cause: str
    sender: str
    objects: list[str]
    events: list[str]
    description: str
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        oid = self.oid

        family = self.family

        kind = self.kind

        clears = self.clears



        severity = self.severity

        probable_cause = self.probable_cause

        sender = self.sender

        objects = self.objects



        events = self.events



        description = self.description


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "name": name,
            "oid": oid,
            "family": family,
            "kind": kind,
            "clears": clears,
            "severity": severity,
            "probable_cause": probable_cause,
            "sender": sender,
            "objects": objects,
            "events": events,
            "description": description,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        oid = d.pop("oid")

        family = d.pop("family")

        kind = d.pop("kind")

        clears = cast(list[str], d.pop("clears"))


        severity = d.pop("severity")

        probable_cause = d.pop("probable_cause")

        sender = d.pop("sender")

        objects = cast(list[str], d.pop("objects"))


        events = cast(list[str], d.pop("events"))


        description = d.pop("description")

        snmp_trap_view = cls(
            name=name,
            oid=oid,
            family=family,
            kind=kind,
            clears=clears,
            severity=severity,
            probable_cause=probable_cause,
            sender=sender,
            objects=objects,
            events=events,
            description=description,
        )


        snmp_trap_view.additional_properties = d
        return snmp_trap_view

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
