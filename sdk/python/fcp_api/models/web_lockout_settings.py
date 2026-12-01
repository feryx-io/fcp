from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset






T = TypeVar("T", bound="WebLockoutSettings")



@_attrs_define
class WebLockoutSettings:
    """ How the web and API lock an account that keeps failing sign-in.

        Attributes:
            max_failed_attempts (int):
            lockout_secs (int):
            max_failed_per_source (int | Unset): Failed sign-ins from one address, whatever names it tries, within
                `source_window_secs` that block it for `source_block_secs`; 0 turns
                the limit off.
            source_window_secs (int | Unset):
            source_block_secs (int | Unset):
     """

    max_failed_attempts: int
    lockout_secs: int
    max_failed_per_source: int | Unset = UNSET
    source_window_secs: int | Unset = UNSET
    source_block_secs: int | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        max_failed_attempts = self.max_failed_attempts

        lockout_secs = self.lockout_secs

        max_failed_per_source = self.max_failed_per_source

        source_window_secs = self.source_window_secs

        source_block_secs = self.source_block_secs


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "max_failed_attempts": max_failed_attempts,
            "lockout_secs": lockout_secs,
        })
        if max_failed_per_source is not UNSET:
            field_dict["max_failed_per_source"] = max_failed_per_source
        if source_window_secs is not UNSET:
            field_dict["source_window_secs"] = source_window_secs
        if source_block_secs is not UNSET:
            field_dict["source_block_secs"] = source_block_secs

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        max_failed_attempts = d.pop("max_failed_attempts")

        lockout_secs = d.pop("lockout_secs")

        max_failed_per_source = d.pop("max_failed_per_source", UNSET)

        source_window_secs = d.pop("source_window_secs", UNSET)

        source_block_secs = d.pop("source_block_secs", UNSET)

        web_lockout_settings = cls(
            max_failed_attempts=max_failed_attempts,
            lockout_secs=lockout_secs,
            max_failed_per_source=max_failed_per_source,
            source_window_secs=source_window_secs,
            source_block_secs=source_block_secs,
        )


        web_lockout_settings.additional_properties = d
        return web_lockout_settings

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
