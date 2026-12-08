from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset






T = TypeVar("T", bound="HmrCondition")



@_attrs_define
class HmrCondition:
    """ Condition that must match for a rule to fire (all conditions are ANDed).

        Attributes:
            header_name (str): Header to check. Special values: `$request-uri`, `$method`, `$status-code`.
            pattern (str): Regex pattern to match against the header value.
            negate (bool | Unset): If true, the condition passes when the pattern does NOT match.
     """

    header_name: str
    pattern: str
    negate: bool | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        header_name = self.header_name

        pattern = self.pattern

        negate = self.negate


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "header_name": header_name,
            "pattern": pattern,
        })
        if negate is not UNSET:
            field_dict["negate"] = negate

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        header_name = d.pop("header_name")

        pattern = d.pop("pattern")

        negate = d.pop("negate", UNSET)

        hmr_condition = cls(
            header_name=header_name,
            pattern=pattern,
            negate=negate,
        )

        return hmr_condition

