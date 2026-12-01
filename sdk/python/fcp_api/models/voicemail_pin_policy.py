from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset






T = TypeVar("T", bound="VoicemailPinPolicy")



@_attrs_define
class VoicemailPinPolicy:
    """ What a tenant (or the platform, by default) asks of a voicemail PIN.

        Attributes:
            max_failed_attempts (int | Unset): Wrong PINs, across calls, that lock the mailbox (3 to 50).
            lockout_secs (int | Unset): How long a lock lasts: 0 until someone unlocks it, else 60 to 604800
                seconds.
            min_length (int | Unset): The shortest PIN (4 to 12 digits).
            max_length (int | Unset): The longest PIN (`min_length` to 16 digits).
            reject_trivial (bool | Unset): Refuse repeats, runs, repeated groups and the most guessed PINs.
            reject_extension (bool | Unset): Refuse the mailbox's own extension, or its reverse.
            attempts_per_call (int | Unset): Tries in one call before it is hung up (1 to 10).
     """

    max_failed_attempts: int | Unset = UNSET
    lockout_secs: int | Unset = UNSET
    min_length: int | Unset = UNSET
    max_length: int | Unset = UNSET
    reject_trivial: bool | Unset = UNSET
    reject_extension: bool | Unset = UNSET
    attempts_per_call: int | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        max_failed_attempts = self.max_failed_attempts

        lockout_secs = self.lockout_secs

        min_length = self.min_length

        max_length = self.max_length

        reject_trivial = self.reject_trivial

        reject_extension = self.reject_extension

        attempts_per_call = self.attempts_per_call


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if max_failed_attempts is not UNSET:
            field_dict["max_failed_attempts"] = max_failed_attempts
        if lockout_secs is not UNSET:
            field_dict["lockout_secs"] = lockout_secs
        if min_length is not UNSET:
            field_dict["min_length"] = min_length
        if max_length is not UNSET:
            field_dict["max_length"] = max_length
        if reject_trivial is not UNSET:
            field_dict["reject_trivial"] = reject_trivial
        if reject_extension is not UNSET:
            field_dict["reject_extension"] = reject_extension
        if attempts_per_call is not UNSET:
            field_dict["attempts_per_call"] = attempts_per_call

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        max_failed_attempts = d.pop("max_failed_attempts", UNSET)

        lockout_secs = d.pop("lockout_secs", UNSET)

        min_length = d.pop("min_length", UNSET)

        max_length = d.pop("max_length", UNSET)

        reject_trivial = d.pop("reject_trivial", UNSET)

        reject_extension = d.pop("reject_extension", UNSET)

        attempts_per_call = d.pop("attempts_per_call", UNSET)

        voicemail_pin_policy = cls(
            max_failed_attempts=max_failed_attempts,
            lockout_secs=lockout_secs,
            min_length=min_length,
            max_length=max_length,
            reject_trivial=reject_trivial,
            reject_extension=reject_extension,
            attempts_per_call=attempts_per_call,
        )


        voicemail_pin_policy.additional_properties = d
        return voicemail_pin_policy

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
