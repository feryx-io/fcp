from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="HuntGroupRequest")



@_attrs_define
class HuntGroupRequest:
    """ What a hunt group is written as; a `PUT` replaces it whole.

        Attributes:
            extension (str):
            name (str):
            strategy (None | str | Unset): `simultaneous` when unset.
            members (list[str] | Unset):
            ring_timeout_secs (int | None | Unset): 20 when unset.
            total_timeout_secs (int | None | Unset): 30 when unset.
            no_answer_destination (None | str | Unset):
            skip_busy (bool | Unset):
            enabled (bool | Unset):
     """

    extension: str
    name: str
    strategy: None | str | Unset = UNSET
    members: list[str] | Unset = UNSET
    ring_timeout_secs: int | None | Unset = UNSET
    total_timeout_secs: int | None | Unset = UNSET
    no_answer_destination: None | str | Unset = UNSET
    skip_busy: bool | Unset = UNSET
    enabled: bool | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        extension = self.extension

        name = self.name

        strategy: None | str | Unset
        if isinstance(self.strategy, Unset):
            strategy = UNSET
        else:
            strategy = self.strategy

        members: list[str] | Unset = UNSET
        if not isinstance(self.members, Unset):
            members = self.members



        ring_timeout_secs: int | None | Unset
        if isinstance(self.ring_timeout_secs, Unset):
            ring_timeout_secs = UNSET
        else:
            ring_timeout_secs = self.ring_timeout_secs

        total_timeout_secs: int | None | Unset
        if isinstance(self.total_timeout_secs, Unset):
            total_timeout_secs = UNSET
        else:
            total_timeout_secs = self.total_timeout_secs

        no_answer_destination: None | str | Unset
        if isinstance(self.no_answer_destination, Unset):
            no_answer_destination = UNSET
        else:
            no_answer_destination = self.no_answer_destination

        skip_busy = self.skip_busy

        enabled = self.enabled


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "extension": extension,
            "name": name,
        })
        if strategy is not UNSET:
            field_dict["strategy"] = strategy
        if members is not UNSET:
            field_dict["members"] = members
        if ring_timeout_secs is not UNSET:
            field_dict["ring_timeout_secs"] = ring_timeout_secs
        if total_timeout_secs is not UNSET:
            field_dict["total_timeout_secs"] = total_timeout_secs
        if no_answer_destination is not UNSET:
            field_dict["no_answer_destination"] = no_answer_destination
        if skip_busy is not UNSET:
            field_dict["skip_busy"] = skip_busy
        if enabled is not UNSET:
            field_dict["enabled"] = enabled

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        extension = d.pop("extension")

        name = d.pop("name")

        def _parse_strategy(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        strategy = _parse_strategy(d.pop("strategy", UNSET))


        members = cast(list[str], d.pop("members", UNSET))


        def _parse_ring_timeout_secs(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        ring_timeout_secs = _parse_ring_timeout_secs(d.pop("ring_timeout_secs", UNSET))


        def _parse_total_timeout_secs(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        total_timeout_secs = _parse_total_timeout_secs(d.pop("total_timeout_secs", UNSET))


        def _parse_no_answer_destination(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        no_answer_destination = _parse_no_answer_destination(d.pop("no_answer_destination", UNSET))


        skip_busy = d.pop("skip_busy", UNSET)

        enabled = d.pop("enabled", UNSET)

        hunt_group_request = cls(
            extension=extension,
            name=name,
            strategy=strategy,
            members=members,
            ring_timeout_secs=ring_timeout_secs,
            total_timeout_secs=total_timeout_secs,
            no_answer_destination=no_answer_destination,
            skip_busy=skip_busy,
            enabled=enabled,
        )

        return hunt_group_request

