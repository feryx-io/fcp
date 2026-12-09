from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.siprec_direction import SiprecDirection
from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="PageSiprecRuleResponseDataItem")



@_attrs_define
class PageSiprecRuleResponseDataItem:
    """ A selective recording rule as the API shows it. Under a `Selective`
    policy a call is recorded when an enabled rule matches it: every filter
    a rule sets must match, an unset one matches every call.

        Attributes:
            id (str):
            name (str):
            enabled (bool):
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
            caller_pattern (None | str | Unset): A regular expression matched against the caller (From).
            callee_pattern (None | str | Unset): A regular expression matched against the callee (To).
            trunk_names (list[str] | None | Unset): The trunks whose calls it matches; unset is any call, with a trunk
                or not.
            direction (None | SiprecDirection | Unset):
     """

    id: str
    name: str
    enabled: bool
    created_at: datetime.datetime
    updated_at: datetime.datetime
    caller_pattern: None | str | Unset = UNSET
    callee_pattern: None | str | Unset = UNSET
    trunk_names: list[str] | None | Unset = UNSET
    direction: None | SiprecDirection | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        name = self.name

        enabled = self.enabled

        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()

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
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "name": name,
            "enabled": enabled,
            "created_at": created_at,
            "updated_at": updated_at,
        })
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
        id = d.pop("id")

        name = d.pop("name")

        enabled = d.pop("enabled")

        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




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


        page_siprec_rule_response_data_item = cls(
            id=id,
            name=name,
            enabled=enabled,
            created_at=created_at,
            updated_at=updated_at,
            caller_pattern=caller_pattern,
            callee_pattern=callee_pattern,
            trunk_names=trunk_names,
            direction=direction,
        )


        page_siprec_rule_response_data_item.additional_properties = d
        return page_siprec_rule_response_data_item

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
