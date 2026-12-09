from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SiprecServerRequest")



@_attrs_define
class SiprecServerRequest:
    """ A recording server, whole: a `PUT` replaces it.

        Attributes:
            name (str):
            uri (str): `sip:` or `sips:`.
            enabled (bool | None | Unset): Default true.
            priority (int | None | Unset): Lower is tried first. Default 1.
     """

    name: str
    uri: str
    enabled: bool | None | Unset = UNSET
    priority: int | None | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        uri = self.uri

        enabled: bool | None | Unset
        if isinstance(self.enabled, Unset):
            enabled = UNSET
        else:
            enabled = self.enabled

        priority: int | None | Unset
        if isinstance(self.priority, Unset):
            priority = UNSET
        else:
            priority = self.priority


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "name": name,
            "uri": uri,
        })
        if enabled is not UNSET:
            field_dict["enabled"] = enabled
        if priority is not UNSET:
            field_dict["priority"] = priority

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        uri = d.pop("uri")

        def _parse_enabled(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        enabled = _parse_enabled(d.pop("enabled", UNSET))


        def _parse_priority(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        priority = _parse_priority(d.pop("priority", UNSET))


        siprec_server_request = cls(
            name=name,
            uri=uri,
            enabled=enabled,
            priority=priority,
        )

        return siprec_server_request

