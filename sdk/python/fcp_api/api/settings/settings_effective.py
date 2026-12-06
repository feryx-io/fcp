from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.effective_settings_view import EffectiveSettingsView
from ...models.error_response import ErrorResponse
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    *,
    service: str | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["service"] = service


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/api/v1/system/settings",
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> EffectiveSettingsView | ErrorResponse:
    if response.status_code == 200:
        response_200 = EffectiveSettingsView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[EffectiveSettingsView | ErrorResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> Response[EffectiveSettingsView | ErrorResponse]:
    """ GET /system/settings — the effective settings by service: each key's
    value (a secret as set or not), where it comes from, and the nodes with
    values of their own.

    Args:
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[EffectiveSettingsView | ErrorResponse]
     """


    kwargs = _get_kwargs(
        service=service,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> EffectiveSettingsView | ErrorResponse | None:
    """ GET /system/settings — the effective settings by service: each key's
    value (a secret as set or not), where it comes from, and the nodes with
    values of their own.

    Args:
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        EffectiveSettingsView | ErrorResponse
     """


    return sync_detailed(
        client=client,
service=service,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> Response[EffectiveSettingsView | ErrorResponse]:
    """ GET /system/settings — the effective settings by service: each key's
    value (a secret as set or not), where it comes from, and the nodes with
    values of their own.

    Args:
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[EffectiveSettingsView | ErrorResponse]
     """


    kwargs = _get_kwargs(
        service=service,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    service: str | Unset = UNSET,

) -> EffectiveSettingsView | ErrorResponse | None:
    """ GET /system/settings — the effective settings by service: each key's
    value (a secret as set or not), where it comes from, and the nodes with
    values of their own.

    Args:
        service (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        EffectiveSettingsView | ErrorResponse
     """


    return (await asyncio_detailed(
        client=client,
service=service,

    )).parsed
