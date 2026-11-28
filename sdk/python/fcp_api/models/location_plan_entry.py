from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.location_dial_plan_view import LocationDialPlanView





T = TypeVar("T", bound="LocationPlanEntry")



@_attrs_define
class LocationPlanEntry:
    """ 
        Attributes:
            location_id (str):
            name (str):
            plan (LocationDialPlanView): A location's dial plan, as the API shows it.
     """

    location_id: str
    name: str
    plan: LocationDialPlanView
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.location_dial_plan_view import LocationDialPlanView # noqa: PLC0415
        location_id = self.location_id

        name = self.name

        plan = self.plan.to_dict()


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "location_id": location_id,
            "name": name,
            "plan": plan,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.location_dial_plan_view import LocationDialPlanView # noqa: PLC0415
        d = dict(src_dict)
        location_id = d.pop("location_id")

        name = d.pop("name")

        plan = LocationDialPlanView.from_dict(d.pop("plan"))




        location_plan_entry = cls(
            location_id=location_id,
            name=name,
            plan=plan,
        )


        location_plan_entry.additional_properties = d
        return location_plan_entry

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
