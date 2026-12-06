from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="RevertInput")



@_attrs_define
class RevertInput:
    """ How to revert a change.

        Attributes:
            skip_secrets (bool | Unset): A secret's old value is never kept, so a change that set one
                cannot put it back: revert the rest and leave the secrets as they
                are.
            confirm (list[str] | Unset): The admin's lifelines the revert touches, each key typed back.
     """

    skip_secrets: bool | Unset = UNSET
    confirm: list[str] | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        skip_secrets = self.skip_secrets

        confirm: list[str] | Unset = UNSET
        if not isinstance(self.confirm, Unset):
            confirm = self.confirm




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if skip_secrets is not UNSET:
            field_dict["skip_secrets"] = skip_secrets
        if confirm is not UNSET:
            field_dict["confirm"] = confirm

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        skip_secrets = d.pop("skip_secrets", UNSET)

        confirm = cast(list[str], d.pop("confirm", UNSET))


        revert_input = cls(
            skip_secrets=skip_secrets,
            confirm=confirm,
        )


        revert_input.additional_properties = d
        return revert_input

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
