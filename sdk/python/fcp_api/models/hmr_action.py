from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.hmr_action_type import HmrActionType
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="HmrAction")



@_attrs_define
class HmrAction:
    """ A single manipulation action within a rule.

        Attributes:
            action_type (HmrActionType): Type of manipulation action.
            header_name (str): Target header name. Special values: `$request-uri`.
            value (None | str | Unset): New value (for Add/Replace) or replacement string (for Modify, supports `$1`
                captures).
            pattern (None | str | Unset): Regex pattern for Modify action (find portion).
     """

    action_type: HmrActionType
    header_name: str
    value: None | str | Unset = UNSET
    pattern: None | str | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        action_type = self.action_type.value

        header_name = self.header_name

        value: None | str | Unset
        if isinstance(self.value, Unset):
            value = UNSET
        else:
            value = self.value

        pattern: None | str | Unset
        if isinstance(self.pattern, Unset):
            pattern = UNSET
        else:
            pattern = self.pattern


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "action_type": action_type,
            "header_name": header_name,
        })
        if value is not UNSET:
            field_dict["value"] = value
        if pattern is not UNSET:
            field_dict["pattern"] = pattern

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        action_type = HmrActionType(d.pop("action_type"))




        header_name = d.pop("header_name")

        def _parse_value(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        value = _parse_value(d.pop("value", UNSET))


        def _parse_pattern(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        pattern = _parse_pattern(d.pop("pattern", UNSET))


        hmr_action = cls(
            action_type=action_type,
            header_name=header_name,
            value=value,
            pattern=pattern,
        )

        return hmr_action

