from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PlatformLcrRouteRequest")



@_attrs_define
class PlatformLcrRouteRequest:
    """ A platform route, whole: a `PUT` replaces it.

        Attributes:
            prefix (str): Digits, with an optional leading `+`; the longest that matches wins.
            trunk_id (str): One of the platform's trunks, by id.
            cost_per_minute (float):
            priority (int | None | Unset): Breaks a tie in cost at one prefix; lower first. Default 100.
            enabled (bool | None | Unset): Default true.
            description (None | str | Unset):
     """

    prefix: str
    trunk_id: str
    cost_per_minute: float
    priority: int | None | Unset = UNSET
    enabled: bool | None | Unset = UNSET
    description: None | str | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        prefix = self.prefix

        trunk_id = self.trunk_id

        cost_per_minute = self.cost_per_minute

        priority: int | None | Unset
        if isinstance(self.priority, Unset):
            priority = UNSET
        else:
            priority = self.priority

        enabled: bool | None | Unset
        if isinstance(self.enabled, Unset):
            enabled = UNSET
        else:
            enabled = self.enabled

        description: None | str | Unset
        if isinstance(self.description, Unset):
            description = UNSET
        else:
            description = self.description


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "prefix": prefix,
            "trunk_id": trunk_id,
            "cost_per_minute": cost_per_minute,
        })
        if priority is not UNSET:
            field_dict["priority"] = priority
        if enabled is not UNSET:
            field_dict["enabled"] = enabled
        if description is not UNSET:
            field_dict["description"] = description

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        prefix = d.pop("prefix")

        trunk_id = d.pop("trunk_id")

        cost_per_minute = d.pop("cost_per_minute")

        def _parse_priority(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        priority = _parse_priority(d.pop("priority", UNSET))


        def _parse_enabled(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        enabled = _parse_enabled(d.pop("enabled", UNSET))


        def _parse_description(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        description = _parse_description(d.pop("description", UNSET))


        platform_lcr_route_request = cls(
            prefix=prefix,
            trunk_id=trunk_id,
            cost_per_minute=cost_per_minute,
            priority=priority,
            enabled=enabled,
            description=description,
        )

        return platform_lcr_route_request

