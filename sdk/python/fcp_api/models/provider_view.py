from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.emergency_state import EmergencyState
from ..models.provider_state_kind import ProviderStateKind
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="ProviderView")



@_attrs_define
class ProviderView:
    """ Where a provider's number stands, as one plain object: the stored
    [`fcp_core::phone_number::ProviderDetails`] flattens a tagged enum, which
    a schema can only say as an `allOf` some generators refuse.

        Attributes:
            state (ProviderStateKind): Where a provider's number stands with the provider (§3.4).
            capabilities (list[str]): `voice`, `sms`, `mms`, `fax`, as the provider reports them.
            provider_number_id (None | str | Unset): Twilio's `PN…`, Telnyx's id; none until delivered.
            order_id (None | str | Unset): The provider's order, while `ordering`.
            reason (None | str | Unset): Why the provider would not deliver it, when `failed`.
            monthly_cost (None | str | Unset): The monthly price shown when it was bought, as the provider wrote it.
            upfront_cost (None | str | Unset):
            currency (None | str | Unset):
            emergency (EmergencyState | None | Unset):
            emergency_reason (None | str | Unset): Why the provider refused the emergency address.
            cnam_listed (None | str | Unset): The caller name the provider lists for it (Telnyx).
     """

    state: ProviderStateKind
    capabilities: list[str]
    provider_number_id: None | str | Unset = UNSET
    order_id: None | str | Unset = UNSET
    reason: None | str | Unset = UNSET
    monthly_cost: None | str | Unset = UNSET
    upfront_cost: None | str | Unset = UNSET
    currency: None | str | Unset = UNSET
    emergency: EmergencyState | None | Unset = UNSET
    emergency_reason: None | str | Unset = UNSET
    cnam_listed: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        state = self.state.value

        capabilities = self.capabilities



        provider_number_id: None | str | Unset
        if isinstance(self.provider_number_id, Unset):
            provider_number_id = UNSET
        else:
            provider_number_id = self.provider_number_id

        order_id: None | str | Unset
        if isinstance(self.order_id, Unset):
            order_id = UNSET
        else:
            order_id = self.order_id

        reason: None | str | Unset
        if isinstance(self.reason, Unset):
            reason = UNSET
        else:
            reason = self.reason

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

        emergency: None | str | Unset
        if isinstance(self.emergency, Unset):
            emergency = UNSET
        elif isinstance(self.emergency, EmergencyState):
            emergency = self.emergency.value
        else:
            emergency = self.emergency

        emergency_reason: None | str | Unset
        if isinstance(self.emergency_reason, Unset):
            emergency_reason = UNSET
        else:
            emergency_reason = self.emergency_reason

        cnam_listed: None | str | Unset
        if isinstance(self.cnam_listed, Unset):
            cnam_listed = UNSET
        else:
            cnam_listed = self.cnam_listed


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "state": state,
            "capabilities": capabilities,
        })
        if provider_number_id is not UNSET:
            field_dict["provider_number_id"] = provider_number_id
        if order_id is not UNSET:
            field_dict["order_id"] = order_id
        if reason is not UNSET:
            field_dict["reason"] = reason
        if monthly_cost is not UNSET:
            field_dict["monthly_cost"] = monthly_cost
        if upfront_cost is not UNSET:
            field_dict["upfront_cost"] = upfront_cost
        if currency is not UNSET:
            field_dict["currency"] = currency
        if emergency is not UNSET:
            field_dict["emergency"] = emergency
        if emergency_reason is not UNSET:
            field_dict["emergency_reason"] = emergency_reason
        if cnam_listed is not UNSET:
            field_dict["cnam_listed"] = cnam_listed

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        state = ProviderStateKind(d.pop("state"))




        capabilities = cast(list[str], d.pop("capabilities"))


        def _parse_provider_number_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        provider_number_id = _parse_provider_number_id(d.pop("provider_number_id", UNSET))


        def _parse_order_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        order_id = _parse_order_id(d.pop("order_id", UNSET))


        def _parse_reason(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reason = _parse_reason(d.pop("reason", UNSET))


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


        def _parse_emergency(data: object) -> EmergencyState | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                emergency_type_0 = EmergencyState(data)



                return emergency_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(EmergencyState | None | Unset, data)

        emergency = _parse_emergency(d.pop("emergency", UNSET))


        def _parse_emergency_reason(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        emergency_reason = _parse_emergency_reason(d.pop("emergency_reason", UNSET))


        def _parse_cnam_listed(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        cnam_listed = _parse_cnam_listed(d.pop("cnam_listed", UNSET))


        provider_view = cls(
            state=state,
            capabilities=capabilities,
            provider_number_id=provider_number_id,
            order_id=order_id,
            reason=reason,
            monthly_cost=monthly_cost,
            upfront_cost=upfront_cost,
            currency=currency,
            emergency=emergency,
            emergency_reason=emergency_reason,
            cnam_listed=cnam_listed,
        )


        provider_view.additional_properties = d
        return provider_view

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
