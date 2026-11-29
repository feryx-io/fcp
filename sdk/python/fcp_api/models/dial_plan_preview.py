from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="DialPlanPreview")



@_attrs_define
class DialPlanPreview:
    """ What a string reaches by the dial plan.

        Attributes:
            reaches (str): `operator`, `outside`, `extension` (numbering by location: the
                extension found, by site code or at the caller's location),
                `nothing` (numbering by location: no such extension where it was
                looked for), or `unchanged` (the call path decides as before: an
                extension, a number, a feature code…).
            why (str): Why, in a sentence.
            target (None | str | Unset): The operator's target, or the outside number.
     """

    reaches: str
    why: str
    target: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        reaches = self.reaches

        why = self.why

        target: None | str | Unset
        if isinstance(self.target, Unset):
            target = UNSET
        else:
            target = self.target


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "reaches": reaches,
            "why": why,
        })
        if target is not UNSET:
            field_dict["target"] = target

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        reaches = d.pop("reaches")

        why = d.pop("why")

        def _parse_target(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        target = _parse_target(d.pop("target", UNSET))


        dial_plan_preview = cls(
            reaches=reaches,
            why=why,
            target=target,
        )


        dial_plan_preview.additional_properties = d
        return dial_plan_preview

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
