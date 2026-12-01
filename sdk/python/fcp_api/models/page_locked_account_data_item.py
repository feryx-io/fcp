from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast






T = TypeVar("T", bound="PageLockedAccountDataItem")



@_attrs_define
class PageLockedAccountDataItem:
    """ An account locked for failing web sign-in.

        Attributes:
            user_id (str):
            username (str):
            tenant_id (str):
            failed_attempts (int):
            locked_until (str): RFC 3339.
            source_ips (list[str]): The addresses the failures that locked it came from, most recent
                last.
     """

    user_id: str
    username: str
    tenant_id: str
    failed_attempts: int
    locked_until: str
    source_ips: list[str]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        user_id = self.user_id

        username = self.username

        tenant_id = self.tenant_id

        failed_attempts = self.failed_attempts

        locked_until = self.locked_until

        source_ips = self.source_ips




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "user_id": user_id,
            "username": username,
            "tenant_id": tenant_id,
            "failed_attempts": failed_attempts,
            "locked_until": locked_until,
            "source_ips": source_ips,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        user_id = d.pop("user_id")

        username = d.pop("username")

        tenant_id = d.pop("tenant_id")

        failed_attempts = d.pop("failed_attempts")

        locked_until = d.pop("locked_until")

        source_ips = cast(list[str], d.pop("source_ips"))


        page_locked_account_data_item = cls(
            user_id=user_id,
            username=username,
            tenant_id=tenant_id,
            failed_attempts=failed_attempts,
            locked_until=locked_until,
            source_ips=source_ips,
        )


        page_locked_account_data_item.additional_properties = d
        return page_locked_account_data_item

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
