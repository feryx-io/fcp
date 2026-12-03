from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PstnOfferInput")



@_attrs_define
class PstnOfferInput:
    """ The terms to offer a platform account on.

        Attributes:
            may_buy (bool | Unset): The tenant may buy numbers from it (default true).
            max_numbers (int | None | Unset): How many numbers it may hold there; none is no limit.
     """

    may_buy: bool | Unset = UNSET
    max_numbers: int | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        may_buy = self.may_buy

        max_numbers: int | None | Unset
        if isinstance(self.max_numbers, Unset):
            max_numbers = UNSET
        else:
            max_numbers = self.max_numbers


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if may_buy is not UNSET:
            field_dict["may_buy"] = may_buy
        if max_numbers is not UNSET:
            field_dict["max_numbers"] = max_numbers

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        may_buy = d.pop("may_buy", UNSET)

        def _parse_max_numbers(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        max_numbers = _parse_max_numbers(d.pop("max_numbers", UNSET))


        pstn_offer_input = cls(
            may_buy=may_buy,
            max_numbers=max_numbers,
        )


        pstn_offer_input.additional_properties = d
        return pstn_offer_input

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
