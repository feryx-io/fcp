from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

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
            repeat_window_secs (int | Unset): How long a source's blocks are remembered: a block made within this
                of earlier ones is a repeat.
            escalate (bool | Unset): Each repeat within the window doubles the block, up to a day.
            deny_after_blocks (int | Unset): A source blocked this many times within the window is given a deny
                rule by the admin; 0 never.
            deny_secs (int | Unset): How long an automatic deny rule lasts.
            max_unanswered (int | Unset): Challenges a source leaves unanswered within
                `unanswered_window_secs` that block it (§2.2): requests with no
                credentials, or with a nonce this node never issued, from a source
                that has not signed in since. 0 is off.
            unanswered_window_secs (int | Unset):
     """

    enabled: bool
    max_failures: int
    window_secs: int
    block_secs: int
    cluster_wide: bool
    repeat_window_secs: int | Unset = UNSET
    escalate: bool | Unset = UNSET
    deny_after_blocks: int | Unset = UNSET
    deny_secs: int | Unset = UNSET
    max_unanswered: int | Unset = UNSET
    unanswered_window_secs: int | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        enabled = self.enabled

        max_failures = self.max_failures

        window_secs = self.window_secs

        block_secs = self.block_secs

        cluster_wide = self.cluster_wide

        repeat_window_secs = self.repeat_window_secs

        escalate = self.escalate

        deny_after_blocks = self.deny_after_blocks

        deny_secs = self.deny_secs

        max_unanswered = self.max_unanswered

        unanswered_window_secs = self.unanswered_window_secs


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "enabled": enabled,
            "max_failures": max_failures,
            "window_secs": window_secs,
            "block_secs": block_secs,
            "cluster_wide": cluster_wide,
        })
        if repeat_window_secs is not UNSET:
            field_dict["repeat_window_secs"] = repeat_window_secs
        if escalate is not UNSET:
            field_dict["escalate"] = escalate
        if deny_after_blocks is not UNSET:
            field_dict["deny_after_blocks"] = deny_after_blocks
        if deny_secs is not UNSET:
            field_dict["deny_secs"] = deny_secs
        if max_unanswered is not UNSET:
            field_dict["max_unanswered"] = max_unanswered
        if unanswered_window_secs is not UNSET:
            field_dict["unanswered_window_secs"] = unanswered_window_secs

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        enabled = d.pop("enabled")

        max_failures = d.pop("max_failures")

        window_secs = d.pop("window_secs")

        block_secs = d.pop("block_secs")

        cluster_wide = d.pop("cluster_wide")

        repeat_window_secs = d.pop("repeat_window_secs", UNSET)

        escalate = d.pop("escalate", UNSET)

        deny_after_blocks = d.pop("deny_after_blocks", UNSET)

        deny_secs = d.pop("deny_secs", UNSET)

        max_unanswered = d.pop("max_unanswered", UNSET)

        unanswered_window_secs = d.pop("unanswered_window_secs", UNSET)

        sip_block_settings = cls(
            enabled=enabled,
            max_failures=max_failures,
            window_secs=window_secs,
            block_secs=block_secs,
            cluster_wide=cluster_wide,
            repeat_window_secs=repeat_window_secs,
            escalate=escalate,
            deny_after_blocks=deny_after_blocks,
            deny_secs=deny_secs,
            max_unanswered=max_unanswered,
            unanswered_window_secs=unanswered_window_secs,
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
