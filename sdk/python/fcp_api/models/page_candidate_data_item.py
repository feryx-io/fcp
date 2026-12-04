from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.address_requirement import AddressRequirement
from ..models.number_kind import NumberKind
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageCandidateDataItem")



@_attrs_define
class PageCandidateDataItem:
    """ A number for sale.

        Attributes:
            phone_number (str): E.164 with its `+`.
            kind (NumberKind): A kind of number.
            address_required (AddressRequirement): What buying a number asks for beside money (§3.4).
            locality (None | str | Unset):
            region (None | str | Unset):
            monthly_cost (None | str | Unset):
            upfront_cost (None | str | Unset):
            currency (None | str | Unset):
     """

    phone_number: str
    kind: NumberKind
    address_required: AddressRequirement
    locality: None | str | Unset = UNSET
    region: None | str | Unset = UNSET
    monthly_cost: None | str | Unset = UNSET
    upfront_cost: None | str | Unset = UNSET
    currency: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        phone_number = self.phone_number

        kind = self.kind.value

        address_required = self.address_required.value

        locality: None | str | Unset
        if isinstance(self.locality, Unset):
            locality = UNSET
        else:
            locality = self.locality

        region: None | str | Unset
        if isinstance(self.region, Unset):
            region = UNSET
        else:
            region = self.region

        monthly_cost: None | str | Unset
        if isinstance(self.monthly_cost, Unset):
            monthly_cost = UNSET
        else:
            monthly_cost = self.monthly_cost

        upfront_cost: None | str | Unset
        if isinstance(self.upfront_cost, Unset):
            upfront_cost = UNSET
        else:
            upfront_cost = self.upfront_cost

        currency: None | str | Unset
        if isinstance(self.currency, Unset):
            currency = UNSET
        else:
            currency = self.currency


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "phone_number": phone_number,
            "kind": kind,
            "address_required": address_required,
        })
        if locality is not UNSET:
            field_dict["locality"] = locality
        if region is not UNSET:
            field_dict["region"] = region
        if monthly_cost is not UNSET:
            field_dict["monthly_cost"] = monthly_cost
        if upfront_cost is not UNSET:
            field_dict["upfront_cost"] = upfront_cost
        if currency is not UNSET:
            field_dict["currency"] = currency

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        phone_number = d.pop("phone_number")

        kind = NumberKind(d.pop("kind"))




        address_required = AddressRequirement(d.pop("address_required"))




        def _parse_locality(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        locality = _parse_locality(d.pop("locality", UNSET))


        def _parse_region(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        region = _parse_region(d.pop("region", UNSET))


        def _parse_monthly_cost(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        monthly_cost = _parse_monthly_cost(d.pop("monthly_cost", UNSET))


        def _parse_upfront_cost(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        upfront_cost = _parse_upfront_cost(d.pop("upfront_cost", UNSET))


        def _parse_currency(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        currency = _parse_currency(d.pop("currency", UNSET))


        page_candidate_data_item = cls(
            phone_number=phone_number,
            kind=kind,
            address_required=address_required,
            locality=locality,
            region=region,
            monthly_cost=monthly_cost,
            upfront_cost=upfront_cost,
            currency=currency,
        )


        page_candidate_data_item.additional_properties = d
        return page_candidate_data_item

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
