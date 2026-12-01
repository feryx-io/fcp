from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast






T = TypeVar("T", bound="PageBlockedWebSourceDataItem")



@_attrs_define
class PageBlockedWebSourceDataItem:
    """ An address refused web sign-in now for failing too often.

        Attributes:
            source (str):
            failures (int):
            usernames (list[str]): The names it tried, most recent last.
            until (str):
            secs_left (int):
     """

    source: str
    failures: int
    usernames: list[str]
    until: str
    secs_left: int
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        source = self.source

        failures = self.failures

        usernames = self.usernames



        until = self.until

        secs_left = self.secs_left


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "source": source,
            "failures": failures,
            "usernames": usernames,
            "until": until,
            "secs_left": secs_left,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        source = d.pop("source")

        failures = d.pop("failures")

        usernames = cast(list[str], d.pop("usernames"))


        until = d.pop("until")

        secs_left = d.pop("secs_left")

        page_blocked_web_source_data_item = cls(
            source=source,
            failures=failures,
            usernames=usernames,
            until=until,
            secs_left=secs_left,
        )


        page_blocked_web_source_data_item.additional_properties = d
        return page_blocked_web_source_data_item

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
