from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="PageHuntGroupResponseDataItem")



@_attrs_define
class PageHuntGroupResponseDataItem:
    """ 
        Attributes:
            id (str):
            tenant_id (str):
            extension (str):
            name (str):
            strategy (str): `simultaneous`, `sequential`, `round_robin` or `random`.
            members (list[str]):
            ring_timeout_secs (int):
            total_timeout_secs (int):
            skip_busy (bool):
            enabled (bool):
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
            no_answer_destination (None | str | Unset):
     """

    id: str
    tenant_id: str
    extension: str
    name: str
    strategy: str
    members: list[str]
    ring_timeout_secs: int
    total_timeout_secs: int
    skip_busy: bool
    enabled: bool
    created_at: datetime.datetime
    updated_at: datetime.datetime
    no_answer_destination: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        tenant_id = self.tenant_id

        extension = self.extension

        name = self.name

        strategy = self.strategy

        members = self.members



        ring_timeout_secs = self.ring_timeout_secs

        total_timeout_secs = self.total_timeout_secs

        skip_busy = self.skip_busy

        enabled = self.enabled

        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()

        no_answer_destination: None | str | Unset
        if isinstance(self.no_answer_destination, Unset):
            no_answer_destination = UNSET
        else:
            no_answer_destination = self.no_answer_destination


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "tenant_id": tenant_id,
            "extension": extension,
            "name": name,
            "strategy": strategy,
            "members": members,
            "ring_timeout_secs": ring_timeout_secs,
            "total_timeout_secs": total_timeout_secs,
            "skip_busy": skip_busy,
            "enabled": enabled,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if no_answer_destination is not UNSET:
            field_dict["no_answer_destination"] = no_answer_destination

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        tenant_id = d.pop("tenant_id")

        extension = d.pop("extension")

        name = d.pop("name")

        strategy = d.pop("strategy")

        members = cast(list[str], d.pop("members"))


        ring_timeout_secs = d.pop("ring_timeout_secs")

        total_timeout_secs = d.pop("total_timeout_secs")

        skip_busy = d.pop("skip_busy")

        enabled = d.pop("enabled")

        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        def _parse_no_answer_destination(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        no_answer_destination = _parse_no_answer_destination(d.pop("no_answer_destination", UNSET))


        page_hunt_group_response_data_item = cls(
            id=id,
            tenant_id=tenant_id,
            extension=extension,
            name=name,
            strategy=strategy,
            members=members,
            ring_timeout_secs=ring_timeout_secs,
            total_timeout_secs=total_timeout_secs,
            skip_busy=skip_busy,
            enabled=enabled,
            created_at=created_at,
            updated_at=updated_at,
            no_answer_destination=no_answer_destination,
        )


        page_hunt_group_response_data_item.additional_properties = d
        return page_hunt_group_response_data_item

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
