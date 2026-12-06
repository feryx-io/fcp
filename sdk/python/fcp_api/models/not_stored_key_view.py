from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset







T = TypeVar("T", bound="NotStoredKeyView")



@_attrs_define
class NotStoredKeyView:
    """ A key of a service's file the store does not take: shown, not set.

        Attributes:
            key (str): The key, or the list or table of tables holding it.
            description (str):
            mode (str): `bootstrap` (stays in the node's file or environment),
                `never_read` (no binary reads it) or `content` (records, moving to
                tables of their own).
            why (str): Why it is not a setting here.
     """

    key: str
    description: str
    mode: str
    why: str
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        key = self.key

        description = self.description

        mode = self.mode

        why = self.why


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "key": key,
            "description": description,
            "mode": mode,
            "why": why,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        key = d.pop("key")

        description = d.pop("description")

        mode = d.pop("mode")

        why = d.pop("why")

        not_stored_key_view = cls(
            key=key,
            description=description,
            mode=mode,
            why=why,
        )


        not_stored_key_view.additional_properties = d
        return not_stored_key_view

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
