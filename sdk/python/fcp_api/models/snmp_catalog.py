from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.snmp_event_view import SnmpEventView
  from ..models.snmp_trap_view import SnmpTrapView





T = TypeVar("T", bound="SnmpCatalog")



@_attrs_define
class SnmpCatalog:
    """ The catalog.

        Attributes:
            enterprise_number (int): The enterprise number every OID sits under.
            enterprise_number_is_placeholder (bool): The enterprise number is RFC 5612's documentation number, until
                Feryx's own is assigned.
            generic_oid (str):
            traps (list[SnmpTrapView]):
            events (list[SnmpEventView]):
     """

    enterprise_number: int
    enterprise_number_is_placeholder: bool
    generic_oid: str
    traps: list[SnmpTrapView]
    events: list[SnmpEventView]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.snmp_event_view import SnmpEventView # noqa: PLC0415
        from ..models.snmp_trap_view import SnmpTrapView # noqa: PLC0415
        enterprise_number = self.enterprise_number

        enterprise_number_is_placeholder = self.enterprise_number_is_placeholder

        generic_oid = self.generic_oid

        traps = []
        for traps_item_data in self.traps:
            traps_item = traps_item_data.to_dict()
            traps.append(traps_item)



        events = []
        for events_item_data in self.events:
            events_item = events_item_data.to_dict()
            events.append(events_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "enterprise_number": enterprise_number,
            "enterprise_number_is_placeholder": enterprise_number_is_placeholder,
            "generic_oid": generic_oid,
            "traps": traps,
            "events": events,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.snmp_event_view import SnmpEventView # noqa: PLC0415
        from ..models.snmp_trap_view import SnmpTrapView # noqa: PLC0415
        d = dict(src_dict)
        enterprise_number = d.pop("enterprise_number")

        enterprise_number_is_placeholder = d.pop("enterprise_number_is_placeholder")

        generic_oid = d.pop("generic_oid")

        traps = []
        _traps = d.pop("traps")
        for traps_item_data in (_traps):
            traps_item = SnmpTrapView.from_dict(traps_item_data)



            traps.append(traps_item)


        events = []
        _events = d.pop("events")
        for events_item_data in (_events):
            events_item = SnmpEventView.from_dict(events_item_data)



            events.append(events_item)


        snmp_catalog = cls(
            enterprise_number=enterprise_number,
            enterprise_number_is_placeholder=enterprise_number_is_placeholder,
            generic_oid=generic_oid,
            traps=traps,
            events=events,
        )


        snmp_catalog.additional_properties = d
        return snmp_catalog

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
