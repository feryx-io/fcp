from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="PagePlatformLcrRouteResponseDataItem")



@_attrs_define
class PagePlatformLcrRouteResponseDataItem:
    """ One of the platform's least-cost routes: what an SBC's `[core.lcr]
    routes` held (`docs/CONFIGURATION_IN_DATABASE.md` C9f1). It prices one
    of the platform's trunks, by id; an SBC with `[core.lcr] enabled` orders
    the platform's trunks by these.

        Attributes:
            id (str):
            prefix (str):
            trunk_id (str): A platform trunk's id: `platform:<name>` for one moved from a file.
            cost_per_minute (float):
            priority (int):
            enabled (bool):
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
            description (None | str | Unset):
     """

    id: str
    prefix: str
    trunk_id: str
    cost_per_minute: float
    priority: int
    enabled: bool
    created_at: datetime.datetime
    updated_at: datetime.datetime
    description: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        prefix = self.prefix

        trunk_id = self.trunk_id

        cost_per_minute = self.cost_per_minute

        priority = self.priority

        enabled = self.enabled

        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()

        description: None | str | Unset
        if isinstance(self.description, Unset):
            description = UNSET
        else:
            description = self.description


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "prefix": prefix,
            "trunk_id": trunk_id,
            "cost_per_minute": cost_per_minute,
            "priority": priority,
            "enabled": enabled,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if description is not UNSET:
            field_dict["description"] = description

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        prefix = d.pop("prefix")

        trunk_id = d.pop("trunk_id")

        cost_per_minute = d.pop("cost_per_minute")

        priority = d.pop("priority")

        enabled = d.pop("enabled")

        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        def _parse_description(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        description = _parse_description(d.pop("description", UNSET))


        page_platform_lcr_route_response_data_item = cls(
            id=id,
            prefix=prefix,
            trunk_id=trunk_id,
            cost_per_minute=cost_per_minute,
            priority=priority,
            enabled=enabled,
            created_at=created_at,
            updated_at=updated_at,
            description=description,
        )


        page_platform_lcr_route_response_data_item.additional_properties = d
        return page_platform_lcr_route_response_data_item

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
