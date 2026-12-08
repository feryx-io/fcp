from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="CodeRuleBody")



@_attrs_define
class CodeRuleBody:
    """ When one kind of code is asked for.

        Attributes:
            digits (int): How many digits the code has (1–16): the caller keys that many, or
                fewer and `#`.
            enabled (bool | Unset): Asked for at all.
            required_for (list[str] | Unset): The dialed numbers that ask: `_` then digits, `X` (any digit) and
                `N` (2–9); a prefix ending in `*`; or a number exactly.
     """

    digits: int
    enabled: bool | Unset = UNSET
    required_for: list[str] | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        digits = self.digits

        enabled = self.enabled

        required_for: list[str] | Unset = UNSET
        if not isinstance(self.required_for, Unset):
            required_for = self.required_for




        field_dict: dict[str, Any] = {}

        field_dict.update({
            "digits": digits,
        })
        if enabled is not UNSET:
            field_dict["enabled"] = enabled
        if required_for is not UNSET:
            field_dict["required_for"] = required_for

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        digits = d.pop("digits")

        enabled = d.pop("enabled", UNSET)

        required_for = cast(list[str], d.pop("required_for", UNSET))


        code_rule_body = cls(
            digits=digits,
            enabled=enabled,
            required_for=required_for,
        )

        return code_rule_body

