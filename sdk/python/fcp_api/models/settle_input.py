from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SettleInput")



@_attrs_define
class SettleInput:
    """ How to settle a conflict: keep the value in force, or set one (one of
    the values seen, or any other), checked as any change is.

        Attributes:
            keep (bool | Unset): The value in force stands.
            value (Any | Unset): The value to set (`null` is a value).
            reference (None | str | Unset): A secret given as a secret-manager reference.
            confirm (Any | Unset): The value typed back, for the admin's own lifelines.
     """

    keep: bool | Unset = UNSET
    value: Any | Unset = UNSET
    reference: None | str | Unset = UNSET
    confirm: Any | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        keep = self.keep

        value = self.value

        reference: None | str | Unset
        if isinstance(self.reference, Unset):
            reference = UNSET
        else:
            reference = self.reference

        confirm = self.confirm


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if keep is not UNSET:
            field_dict["keep"] = keep
        if value is not UNSET:
            field_dict["value"] = value
        if reference is not UNSET:
            field_dict["reference"] = reference
        if confirm is not UNSET:
            field_dict["confirm"] = confirm

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        keep = d.pop("keep", UNSET)

        value = d.pop("value", UNSET)

        def _parse_reference(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reference = _parse_reference(d.pop("reference", UNSET))


        confirm = d.pop("confirm", UNSET)

        settle_input = cls(
            keep=keep,
            value=value,
            reference=reference,
            confirm=confirm,
        )


        settle_input.additional_properties = d
        return settle_input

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
