from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast






T = TypeVar("T", bound="QueueHours")



@_attrs_define
class QueueHours:
    """ One weekly window a queue is open in, by its own `timezone`.

        Attributes:
            days (list[int]): Days of the week, 0 = Monday … 6 = Sunday.
            opens (str): `HH:MM`, 24-hour.
            closes (str): `HH:MM`, 24-hour.
     """

    days: list[int]
    opens: str
    closes: str





    def to_dict(self) -> dict[str, Any]:
        days = self.days



        opens = self.opens

        closes = self.closes


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "days": days,
            "opens": opens,
            "closes": closes,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        days = cast(list[int], d.pop("days"))


        opens = d.pop("opens")

        closes = d.pop("closes")

        queue_hours = cls(
            days=days,
            opens=opens,
            closes=closes,
        )

        return queue_hours

