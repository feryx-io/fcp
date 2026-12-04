from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.number_to_import import NumberToImport





T = TypeVar("T", bound="ImportNumbers")



@_attrs_define
class ImportNumbers:
    """ An import.

        Attributes:
            numbers (list[NumberToImport]):
            confirm_moves (bool | Unset): Take numbers that ring somewhere else now onto the connection; they
                stop ringing there.
     """

    numbers: list[NumberToImport]
    confirm_moves: bool | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.number_to_import import NumberToImport # noqa: PLC0415
        numbers = []
        for numbers_item_data in self.numbers:
            numbers_item = numbers_item_data.to_dict()
            numbers.append(numbers_item)



        confirm_moves = self.confirm_moves


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "numbers": numbers,
        })
        if confirm_moves is not UNSET:
            field_dict["confirm_moves"] = confirm_moves

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.number_to_import import NumberToImport # noqa: PLC0415
        d = dict(src_dict)
        numbers = []
        _numbers = d.pop("numbers")
        for numbers_item_data in (_numbers):
            numbers_item = NumberToImport.from_dict(numbers_item_data)



            numbers.append(numbers_item)


        confirm_moves = d.pop("confirm_moves", UNSET)

        import_numbers = cls(
            numbers=numbers,
            confirm_moves=confirm_moves,
        )


        import_numbers.additional_properties = d
        return import_numbers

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
