from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset







T = TypeVar("T", bound="StorageLevels")



@_attrs_define
class StorageLevels:
    """ When a disk is a warning and when critical (`docs/STORAGE_MONITORING.md`
    §2): either its used share or its free bytes past the line.

        Attributes:
            warning_percent (int):
            warning_free_bytes (int):
            critical_percent (int):
            critical_free_bytes (int):
     """

    warning_percent: int
    warning_free_bytes: int
    critical_percent: int
    critical_free_bytes: int
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        warning_percent = self.warning_percent

        warning_free_bytes = self.warning_free_bytes

        critical_percent = self.critical_percent

        critical_free_bytes = self.critical_free_bytes


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "warning_percent": warning_percent,
            "warning_free_bytes": warning_free_bytes,
            "critical_percent": critical_percent,
            "critical_free_bytes": critical_free_bytes,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        warning_percent = d.pop("warning_percent")

        warning_free_bytes = d.pop("warning_free_bytes")

        critical_percent = d.pop("critical_percent")

        critical_free_bytes = d.pop("critical_free_bytes")

        storage_levels = cls(
            warning_percent=warning_percent,
            warning_free_bytes=warning_free_bytes,
            critical_percent=critical_percent,
            critical_free_bytes=critical_free_bytes,
        )


        storage_levels.additional_properties = d
        return storage_levels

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
