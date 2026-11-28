from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.location_plan_entry import LocationPlanEntry
  from ..models.tenant_dial_plan_view import TenantDialPlanView





T = TypeVar("T", bound="DialPlansView")



@_attrs_define
class DialPlansView:
    """ The tenant's and every location's dial plans.

        Attributes:
            tenant (TenantDialPlanView): The tenant's dial plan, as the API shows it.
            locations (list[LocationPlanEntry]):
     """

    tenant: TenantDialPlanView
    locations: list[LocationPlanEntry]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.location_plan_entry import LocationPlanEntry # noqa: PLC0415
        from ..models.tenant_dial_plan_view import TenantDialPlanView # noqa: PLC0415
        tenant = self.tenant.to_dict()

        locations = []
        for locations_item_data in self.locations:
            locations_item = locations_item_data.to_dict()
            locations.append(locations_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "tenant": tenant,
            "locations": locations,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.location_plan_entry import LocationPlanEntry # noqa: PLC0415
        from ..models.tenant_dial_plan_view import TenantDialPlanView # noqa: PLC0415
        d = dict(src_dict)
        tenant = TenantDialPlanView.from_dict(d.pop("tenant"))




        locations = []
        _locations = d.pop("locations")
        for locations_item_data in (_locations):
            locations_item = LocationPlanEntry.from_dict(locations_item_data)



            locations.append(locations_item)


        dial_plans_view = cls(
            tenant=tenant,
            locations=locations,
        )


        dial_plans_view.additional_properties = d
        return dial_plans_view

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
