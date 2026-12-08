from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PickupGroupRequest")



@_attrs_define
class PickupGroupRequest:
    """ What a pickup group is written as; a `PUT` replaces it whole.

        Attributes:
            name (str):
            members (list[str] | Unset):
     """

    name: str
    members: list[str] | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        members: list[str] | Unset = UNSET
        if not isinstance(self.members, Unset):
            members = self.members




        field_dict: dict[str, Any] = {}

        field_dict.update({
            "name": name,
        })
        if members is not UNSET:
            field_dict["members"] = members

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        members = cast(list[str], d.pop("members", UNSET))


        pickup_group_request = cls(
            name=name,
            members=members,
        )

        return pickup_group_request

