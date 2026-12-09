from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.siprec_direction import SiprecDirection
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SiprecRuleRequest")



@_attrs_define
class SiprecRuleRequest:
    """ A selective recording rule, whole: a `PUT` replaces it.

        Attributes:
            name (str):
            enabled (bool | None | Unset): Default true.
            caller_pattern (None | str | Unset):
            callee_pattern (None | str | Unset):
            trunk_names (list[str] | None | Unset):
            direction (None | SiprecDirection | Unset):
     """

    name: str
    enabled: bool | None | Unset = UNSET
    caller_pattern: None | str | Unset = UNSET
    callee_pattern: None | str | Unset = UNSET
    trunk_names: list[str] | None | Unset = UNSET
    direction: None | SiprecDirection | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        enabled: bool | None | Unset
        if isinstance(self.enabled, Unset):
            enabled = UNSET
        else:
            enabled = self.enabled

        caller_pattern: None | str | Unset
        if isinstance(self.caller_pattern, Unset):
            caller_pattern = UNSET
        else:
            caller_pattern = self.caller_pattern

        callee_pattern: None | str | Unset
        if isinstance(self.callee_pattern, Unset):
            callee_pattern = UNSET
        else:
            callee_pattern = self.callee_pattern

        trunk_names: list[str] | None | Unset
        if isinstance(self.trunk_names, Unset):
            trunk_names = UNSET
        elif isinstance(self.trunk_names, list):
            trunk_names = self.trunk_names


        else:
            trunk_names = self.trunk_names

        direction: None | str | Unset
        if isinstance(self.direction, Unset):
            direction = UNSET
        elif isinstance(self.direction, SiprecDirection):
            direction = self.direction.value
        else:
            direction = self.direction


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "name": name,
        })
        if enabled is not UNSET:
            field_dict["enabled"] = enabled
        if caller_pattern is not UNSET:
            field_dict["caller_pattern"] = caller_pattern
        if callee_pattern is not UNSET:
            field_dict["callee_pattern"] = callee_pattern
        if trunk_names is not UNSET:
            field_dict["trunk_names"] = trunk_names
        if direction is not UNSET:
            field_dict["direction"] = direction

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        def _parse_enabled(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        enabled = _parse_enabled(d.pop("enabled", UNSET))


        def _parse_caller_pattern(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        caller_pattern = _parse_caller_pattern(d.pop("caller_pattern", UNSET))


        def _parse_callee_pattern(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        callee_pattern = _parse_callee_pattern(d.pop("callee_pattern", UNSET))


        def _parse_trunk_names(data: object) -> list[str] | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                trunk_names_type_0 = cast(list[str], data)

                return trunk_names_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(list[str] | None | Unset, data)

        trunk_names = _parse_trunk_names(d.pop("trunk_names", UNSET))


        def _parse_direction(data: object) -> None | SiprecDirection | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                direction_type_0 = SiprecDirection(data)



                return direction_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | SiprecDirection | Unset, data)

        direction = _parse_direction(d.pop("direction", UNSET))


        siprec_rule_request = cls(
            name=name,
            enabled=enabled,
            caller_pattern=caller_pattern,
            callee_pattern=callee_pattern,
            trunk_names=trunk_names,
            direction=direction,
        )

        return siprec_rule_request

