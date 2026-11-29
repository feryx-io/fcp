from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset







T = TypeVar("T", bound="SipBlockSettings")



@_attrs_define
class SipBlockSettings:
    """ How a node blocks a source that keeps failing SIP authentication.

        Attributes:
            enabled (bool): Off: nothing is counted or blocked (deny rules still refuse).
            max_failures (int): Failures from one source within `window_secs` that block it.
            window_secs (int):
            block_secs (int):
            cluster_wide (bool): A block made on any node applies on every node.
     """

    enabled: bool
    max_failures: int
    window_secs: int
    block_secs: int
    cluster_wide: bool
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        enabled = self.enabled

        max_failures = self.max_failures

        window_secs = self.window_secs

        block_secs = self.block_secs

        cluster_wide = self.cluster_wide


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "enabled": enabled,
            "max_failures": max_failures,
            "window_secs": window_secs,
            "block_secs": block_secs,
            "cluster_wide": cluster_wide,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        enabled = d.pop("enabled")

        max_failures = d.pop("max_failures")

        window_secs = d.pop("window_secs")

        block_secs = d.pop("block_secs")

        cluster_wide = d.pop("cluster_wide")

        sip_block_settings = cls(
            enabled=enabled,
            max_failures=max_failures,
            window_secs=window_secs,
            block_secs=block_secs,
            cluster_wide=cluster_wide,
        )


        sip_block_settings.additional_properties = d
        return sip_block_settings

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
